import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import build


class VerifyRiscvArchitecture(unittest.TestCase):
    SOFT = "riscv32imac-unknown-none-elf"
    SINGLE = "riscv32imafc-unknown-none-elf"

    def verify(self, output, target):
        image = Path("application.elf")
        with patch.object(build, "find_target_tool", return_value="llvm-readelf") as find_tool, \
                patch.object(build.subprocess, "check_output", return_value=output) as read:
            build.verify_riscv_architecture(image, target)
            find_tool.assert_called_once_with(target, "readelf")
            read.assert_called_once_with(["llvm-readelf", "--arch-specific", image], text=True)

    def test_accepts_firmware_extensions(self):
        self.verify("Value: rv32i2p1_m2p0_a2p1_c2p0_zmmul1p0_zaamo1p0_zalrsc1p0_zca1p0"
                    "_zicsr2p0_zifencei2p0", self.SOFT)
        self.verify("Value: rv32i2p1_f2p2_c2p0_zcf1p0", self.SINGLE)

    def test_rejects_extensions_absent_from_the_firmware(self):
        for target, architecture, extension in [
            (self.SOFT, "rv32i2p1_f2p2", "f"),
            (self.SINGLE, "rv32i2p1_d2p2", "d"),
        ]:
            with self.subTest(target=target), self.assertRaisesRegex(SystemExit, f"firmware lacks {extension}"):
                self.verify(f"Value: {architecture}", target)

    def test_rejects_missing_or_malformed_architecture(self):
        with self.assertRaisesRegex(SystemExit, "missing RISC-V architecture attribute"):
            self.verify("Value: 16", self.SOFT)
        with self.assertRaisesRegex(SystemExit, "invalid RISC-V extension"):
            self.verify("Value: rv32i2p1_invalid", self.SOFT)

    def test_accepts_implied_and_spelled_zicsr_and_zifencei(self):
        for architecture in ("rv32i2p1_m2p0_c2p0", "rv32i2p1_zicsr2p0", "rv32i2p1_zifencei2p0",
                             "rv32i2p1_zicsr2p0_zifencei2p0_m2p0_c2p0"):
            with self.subTest(architecture=architecture):
                self.verify(f"Value: {architecture}", self.SOFT)

    def test_rejects_another_base_or_an_extra_extension(self):
        for architecture, message in [
            ("rv64i2p1", "is not rv32"),
            ("rv32i2p1_zbb1p0", "firmware lacks zbb"),
            ("rv32i2p1_zve32x1p0", "firmware lacks zve32x"),
            ("rv32i2p1_xtheadba1p0", "firmware lacks xtheadba"),
            ("rv32i2p1_m2p0_a2p1_c2p0_zcf1p0", "firmware lacks zcf"),
            ("rv32e2p0", "firmware lacks e"),
        ]:
            with self.subTest(architecture=architecture), self.assertRaisesRegex(SystemExit, message):
                self.verify(f"Value: {architecture}", self.SOFT)

    def test_checks_every_member_of_an_archive(self):
        member = "\nFile: lib.a({name})\nBuildAttributes {{\n{body}}}\n"
        good = "  Attribute {\n    Value: rv32i2p1_m2p0_c2p0\n  }\n"
        larger = "  Attribute {\n    Value: rv32i2p1_f2p2\n  }\n"
        self.verify(member.format(name="a.o", body=good) + member.format(name="b.o", body=good),
                    self.SOFT)
        with self.assertRaisesRegex(SystemExit, r"lib\.a\(b\.o\): RISC-V firmware lacks f"):
            self.verify(member.format(name="a.o", body=good)
                        + member.format(name="b.o", body=larger), self.SOFT)
        # A member without attributes is not hidden by a member that has them.
        with self.assertRaisesRegex(SystemExit,
                                    r"lib\.a\(b_noattr\.o\): missing RISC-V architecture"):
            self.verify(member.format(name="a.o", body=good)
                        + member.format(name="b_noattr.o", body=""), self.SOFT)

    def test_reads_the_target_set_from_the_shared_files(self):
        self.assertEqual(build.riscv_declared_extensions(self.SOFT), set("imac"))
        self.assertEqual(build.riscv_declared_extensions(self.SINGLE), set("imafc"))
        self.assertTrue({"zicsr", "zifencei", "zmmul", "zaamo", "zalrsc", "zca"}
                        <= build.riscv_firmware_extensions(self.SOFT))
        self.assertTrue({"f", "zcf"} <= build.riscv_firmware_extensions(self.SINGLE))
        self.assertFalse({"f", "zcf"} & build.riscv_firmware_extensions(self.SOFT))
        with self.assertRaisesRegex(SystemExit, "declares no extensions"):
            build.riscv_declared_extensions("riscv32imc-unknown-none-elf")


class RiscvTargetDeclarationTest(unittest.TestCase):
    """riscv_targets.txt is the one list of base extensions, read by this tool and by the
    loader build script. The build script fails when a Rust target differs from the list;
    these tests check the list against the SDK target table and against rustc."""

    def riscv_targets(self):
        return {name for name, config in build.TARGETS.items()
                if config["machine"] == "riscv32"}

    def test_lists_exactly_the_riscv_sdk_targets(self):
        declared = {name for name, *_ in build.loader_policy_lines("riscv_targets.txt")}
        self.assertEqual(declared, self.riscv_targets())

    def test_matches_the_march_option_of_each_sdk_target(self):
        for target in self.riscv_targets():
            march = next(flag for flag in build.TARGETS[target]["flags"]
                         if flag.startswith("-march=rv32"))
            with self.subTest(target=target):
                self.assertEqual(build.riscv_declared_extensions(target),
                                 set(march.removeprefix("-march=rv32")))

    def test_matches_the_float_abi_of_each_sdk_target(self):
        for target in self.riscv_targets():
            declared = build.riscv_declared_extensions(target)
            with self.subTest(target=target):
                self.assertEqual("f" in declared, build.TARGETS[target]["float_abi"] == "single")
                self.assertNotIn("d", declared)

    @unittest.skipUnless(shutil.which("rustc"), "needs rustc")
    def test_matches_the_default_features_of_rustc(self):
        # The loader build script derives the same set: the target features of rustc, the
        # base `i`, and the float extensions from the target name, which rustc hides.
        for target in self.riscv_targets():
            cfg = subprocess.run(["rustc", "--print", "cfg", "--target", target],
                                 capture_output=True, text=True, check=True).stdout
            features = set(re.findall(r'target_feature="([^"]+)"', cfg)) | {"i"}
            if build.TARGETS[target]["float_abi"] == "single":
                features.add("f")
            with self.subTest(target=target):
                self.assertEqual(build.riscv_apply_rules(features),
                                 build.riscv_firmware_extensions(target))


def riscv_object_tools():
    """clang and llvm-readelf, when clang can build RISC-V objects, else None."""
    clang = shutil.which("clang")
    if not clang:
        return None
    readelf = shutil.which("llvm-readelf")
    if not readelf:
        # Debian installs the LLVM tools in a versioned directory off the path.
        found = subprocess.run([clang, "-print-prog-name=llvm-readelf"],
                               capture_output=True, text=True).stdout.strip()
        if not (found and Path(found).is_absolute() and Path(found).exists()):
            return None
        readelf = found
    with tempfile.TemporaryDirectory(prefix="xila-test-riscv-") as directory:
        source = Path(directory) / "probe.c"
        source.write_text("int probe;\n")
        result = subprocess.run([clang, "--target=riscv32-unknown-none-elf", "-march=rv32imac",
                                 "-mabi=ilp32", "-c", str(source), "-o", f"{directory}/probe.o"],
                                capture_output=True)
    return (clang, readelf) if result.returncode == 0 else None


@unittest.skipUnless(riscv_object_tools(), "needs clang with RISC-V support and llvm-readelf")
class RiscvObjectTest(unittest.TestCase):
    """The check reads the attributes of real objects, as `link-archive` does."""

    def setUp(self):
        self.clang, self.readelf = riscv_object_tools()
        # The other LLVM tools sit beside llvm-readelf.
        self.objcopy = str(Path(self.readelf).with_name("llvm-objcopy"))
        self.ar = str(Path(self.readelf).with_name("llvm-ar"))
        self.temporary = tempfile.TemporaryDirectory(prefix="xila-test-riscv-")
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)

    def compile(self, march, abi, extra=()):
        source = self.directory / "program.c"
        source.write_text("int program(int x) { return x * 3; }\n")
        output = self.directory / f"{march}.o"
        subprocess.run([self.clang, "--target=riscv32-unknown-none-elf", f"-march={march}",
                        f"-mabi={abi}", *extra, "-c", str(source), "-o", str(output)], check=True)
        return output

    def verify(self, path, target):
        with patch.object(build, "find_target_tool", return_value=self.readelf):
            build.verify_riscv_architecture(path, target)

    def test_accepts_objects_within_the_target_extensions(self):
        self.verify(self.compile("rv32imac", "ilp32"), VerifyRiscvArchitecture.SOFT)
        self.verify(self.compile("rv32imc", "ilp32"), VerifyRiscvArchitecture.SOFT)
        self.verify(self.compile("rv32imafc", "ilp32f"), VerifyRiscvArchitecture.SINGLE)
        self.verify(self.compile("rv32imac", "ilp32"), VerifyRiscvArchitecture.SINGLE)

    def test_rejects_an_archive_member_without_attributes(self):
        good = self.compile("rv32imac", "ilp32")
        stripped = self.directory / "b_noattr.o"
        subprocess.run([self.objcopy, "--remove-section=.riscv.attributes",
                        str(self.compile("rv32imc", "ilp32")), str(stripped)], check=True)
        archive = self.directory / "mixed.a"
        subprocess.run([self.ar, "rcs", str(archive), str(good), str(stripped)], check=True)
        self.verify(good, VerifyRiscvArchitecture.SOFT)
        with self.assertRaisesRegex(SystemExit, r"b_noattr\.o: missing RISC-V architecture"):
            self.verify(stripped, VerifyRiscvArchitecture.SOFT)
        with self.assertRaisesRegex(SystemExit, r"mixed\.a\(b_noattr\.o\): missing RISC-V architecture"):
            self.verify(archive, VerifyRiscvArchitecture.SOFT)

    def test_rejects_an_object_built_for_a_larger_extension_set(self):
        with self.assertRaisesRegex(SystemExit, "firmware lacks"):
            self.verify(self.compile("rv32imafc", "ilp32f"), VerifyRiscvArchitecture.SOFT)
        with self.assertRaisesRegex(SystemExit, "firmware lacks zbb"):
            self.verify(self.compile("rv32imac_zbb", "ilp32"), VerifyRiscvArchitecture.SOFT)
