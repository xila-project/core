"""Check the Xtensa configuration of linked images and archive members."""

import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import build

TARGET = "xtensa-esp32s3-elf"


def note_output(abi, literals):
    descriptor = f"USE_ABSOLUTE_LITERALS={literals}\nABI={abi}\n\0\0".encode().hex(" ")
    return (
        "Displaying notes found in: .xtensa.info\n"
        "  Owner                Data size  Description\n"
        f"  Xtensa_Info  0x00000020  NT_VERSION (version)  description data: {descriptor}\n"
    )


class XtensaNoteTests(unittest.TestCase):
    def test_lists_exactly_the_xtensa_sdk_targets(self):
        declared = [sdk for _, _, _, *targets in build.loader_policy_lines("xtensa_targets.txt")
                    for sdk in targets]
        expected = [name for name, config in build.TARGETS.items()
                    if config["machine"] == "xtensa"]
        self.assertCountEqual(declared, expected)

    def verify(self, output):
        with (patch.object(build, "find_target_tool", return_value="readelf"),
              patch.object(build.subprocess, "check_output", return_value=output)):
            build.verify_xtensa_configuration("program", TARGET)

    def test_configuration(self):
        self.verify(note_output(0, 0))
        for abi, literals in [(1, 0), (2, 0), (0, 1)]:
            with self.subTest(abi=abi, literals=literals):
                with self.assertRaisesRegex(SystemExit, "incompatible Xtensa"):
                    self.verify(note_output(abi, literals))

    def test_missing_or_invalid_note(self):
        for output, message in [
            ("", "missing .xtensa.info"),
            (note_output(0, 0).replace("Xtensa_Info", "Other"), "invalid .xtensa.info note"),
            (note_output(0, 0) * 2, "more than one .xtensa.info"),
        ]:
            with self.subTest(message=message):
                with self.assertRaisesRegex(SystemExit, message):
                    self.verify(output)

    def test_checks_every_archive_member(self):
        archive = "\nFile: program.a(first.o)\n\n" + note_output(0, 0)
        archive += "\nFile: program.a(second.o)\n\n"
        with self.assertRaisesRegex(SystemExit, r"second.o\): missing"):
            self.verify(archive)
        with self.assertRaisesRegex(SystemExit, r"second.o\): incompatible"):
            self.verify(archive + note_output(1, 0))


class XtensaHardwareAtomicTests(unittest.TestCase):
    def test_disables_hardware_atomics(self):
        self.assertIn("-mdisable-hardware-atomics", build.TARGETS[TARGET]["flags"])

    def test_ignores_literals_that_decode_as_the_instruction(self):
        literal = "00000000 <rewind>:\n  14:\t08e002\ts32c1i\ta0, a0, 32\n"
        write = "00000020 <getc>:\n  21:\t130c80\twsr.scompare1\ta8\n"
        self.assertIsNone(build.XTENSA_HARDWARE_ATOMIC.search(literal + write))
        self.assertIsNotNone(build.XTENSA_HARDWARE_ATOMIC.search(write + literal))


@unittest.skipUnless(shutil.which(f"{TARGET}-gcc"), "needs the Xtensa SDK compiler")
class XtensaImageTests(unittest.TestCase):
    def test_real_images_and_archive(self):
        with tempfile.TemporaryDirectory(prefix="xila-test-xtensa-") as directory:
            directory = Path(directory)
            source = directory / "entry.c"
            source.write_text("int entry(int value) { return value + 0x12345678; }\n")
            objects = []
            for abi in ("windowed", "call0"):
                with self.subTest(abi=abi):
                    object_file = directory / f"{abi}.o"
                    image = directory / f"{abi}.elf"
                    subprocess.run([f"{TARGET}-gcc", f"-mabi={abi}", "-fPIE", "-c",
                                    source, "-o", object_file], check=True)
                    subprocess.run([f"{TARGET}-ld", "-pie", "--no-dynamic-linker",
                                    "-e", "entry", object_file, "-o", image], check=True)
                    if abi == "windowed":
                        build.verify_xtensa_configuration(image, TARGET)
                    else:
                        with self.assertRaisesRegex(SystemExit, "incompatible Xtensa"):
                            build.verify_xtensa_configuration(image, TARGET)
                    objects.append(object_file)

            archive = directory / "program.a"
            subprocess.run([f"{TARGET}-ar", "rcs", archive, *objects], check=True)
            with self.assertRaisesRegex(SystemExit, r"call0.o\): incompatible Xtensa"):
                build.verify_xtensa_configuration(archive, TARGET)

    def test_rejects_hardware_atomics(self):
        with tempfile.TemporaryDirectory(prefix="xila-test-xtensa-") as directory:
            source = Path(directory) / "atomic.c"
            source.write_text("int add(int *value) { return __atomic_fetch_add(value, 1, 5); }\n")
            for option, rejected in [("-mlongcalls", True), ("-mdisable-hardware-atomics", False)]:
                with self.subTest(option=option):
                    object_file = source.with_suffix(".o")
                    subprocess.run([f"{TARGET}-gcc", "-Os", option, "-c", source,
                                    "-o", object_file], check=True)
                    if rejected:
                        with self.assertRaisesRegex(SystemExit, "atomic.o: add uses S32C1I"):
                            build.reject_xtensa_hardware_atomics([object_file], TARGET)
                    else:
                        build.reject_xtensa_hardware_atomics([object_file], TARGET)

    def test_link_explains_an_atomic_operation(self):
        with tempfile.TemporaryDirectory(prefix="xila-test-xtensa-") as directory:
            directory = Path(directory)
            compiler = build.TARGETS[TARGET]["compiler"]
            linker = build.TARGETS[TARGET]["tool_prefix"] + "ld"
            sources = {
                "atomics": build.atomic_warnings_source(),
                "program": "int entry(int *value) { return __atomic_fetch_add(value, 1, 5); }\n",
                "structure": "struct block { int words[4]; };\n"
                             "void entry(_Atomic struct block *shared, struct block *copy) "
                             "{ *copy = *shared; }\n",
                "plain": "int entry(int *value) { return *value; }\n",
            }
            objects = {}
            for name, text in sources.items():
                source = directory / f"{name}.c"
                source.write_text(text)
                objects[name] = source.with_suffix(".o")
                subprocess.run([compiler, "-Os", "-mdisable-hardware-atomics", "-c",
                                source, "-o", objects[name]], check=True)
            for name, succeeds in (("program", False), ("structure", False), ("plain", True)):
                with self.subTest(name=name):
                    result = subprocess.run(
                        [linker, "--fatal-warnings", "-pie", "--no-dynamic-linker",
                         "-e", "entry", objects["atomics"], objects[name],
                         "-o", directory / f"{name}.elf"], capture_output=True, text=True)
                    self.assertEqual(result.returncode == 0, succeeds, result.stderr)
                    self.assertEqual(build.ATOMIC_EXPLANATION in result.stderr, not succeeds)

