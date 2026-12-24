"""Tests for the immutable shared library linker."""

import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest import mock

import shared_library
from check_elf import Elf


class ExportTests(unittest.TestCase):
    def test_versioned_identifier(self):
        self.assertEqual(shared_library.identifier("library_version"), 0x2d440cc2039efb04)

    def test_identifiers_are_sorted(self):
        names = ["first", "second", "third"]
        self.assertEqual(shared_library.exports(names),
                         sorted((shared_library.identifier(name), name) for name in names))

    def test_rejects_duplicate_or_invalid_names(self):
        for names in ([], ["twice", "twice"], ["a) LONG(0"], ["x@2"]):
            with self.subTest(names=names), self.assertRaises(ValueError):
                shared_library.exports(names)

    def test_rejects_collisions(self):
        with mock.patch.object(shared_library, "identifier", return_value=42):
            with self.assertRaisesRegex(ValueError, "first and second"):
                shared_library.exports(["first", "second"])


@unittest.skipUnless(shutil.which("clang") and shutil.which("ld.lld"), "requires clang and ld.lld")
class LibraryTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.work = Path(directory.name)
        self.output = self.work / "libsample.so.1"

    def compile(self, name, source, target, *flags):
        output = self.work / name
        subprocess.run(["clang", "--target=" + target.replace("riscv32imac", "riscv32"), *flags, "-Os", "-fPIC",
                        "-c", "-x", "c", "-", "-o", output], input=source, text=True, check=True)
        return output

    def manifest(self, target):
        float_abi = {"t": "hard", "r": "soft"}.get(target[0])
        (self.work / "sdk.json").write_text(json.dumps({
            "target": target, "data_alignment": 16, "abi": "0.1", "float_abi": float_abi,
        }))

    def link(self, source, target="x86_64-unknown-linux-gnu", *flags):
        self.manifest(target)
        library = self.compile("library.o", source, target, *flags)
        shared_library.link(self.work, self.output, [library], ["first", "second"])

    def test_only_the_link_input_exposes_names(self):
        for target in ("thumbv7em-none-eabihf", "x86_64-unknown-linux-gnu",
                       "aarch64-unknown-linux-gnu", "riscv32imac-unknown-none-elf"):
            with self.subTest(target=target):
                self.link("int first(void){return 1;} int second(void){return 2;}", target)
                image = Elf(self.output.read_bytes())
                self.assertEqual(image.entry, 0)
                self.assertNotIn(b"first", image.data)
                consumer = Elf((self.work / "libsample.so.1.link").read_bytes())
                self.assertIn(b"first", consumer.defined_symbols())
                self.assertIn(b"second", consumer.defined_symbols())

    def test_rejects_writable_storage(self):
        for declaration in ("int value;", "int value = 5;"):
            with self.subTest(declaration=declaration), self.assertRaises(ValueError):
                self.link(declaration + " int first(void){return ++value;} int second(void){return 2;}")
            self.assertFalse(self.output.exists())

    def test_rejects_what_the_loader_cannot_map(self):
        functions = "int first(void){return 1;} int second(void){return 2;}"
        for name, source in {
            "constant": "const int first = 1; int second(void){return 2;}",
            "constructor": functions + "__attribute__((constructor)) void run(void){__asm__ volatile(\"\");}",
            "thread-local": functions + "_Thread_local int value;",
            "relocation": functions + "int (*const table[])(void) = {first};",
        }.items():
            with self.subTest(name), self.assertRaises(ValueError):
                self.link(source)
        with self.assertRaisesRegex(ValueError, "hard-float"):
            self.link(functions, "thumbv7em-none-eabihf", "-mfloat-abi=soft")
        for target in ("xtensa-esp32s3-elf", "thumbv6m-none-eabi"):
            self.manifest(target)
            with self.subTest(target), self.assertRaises(ValueError):
                shared_library.link(self.work, self.output, [], ["first"])
        self.output = self.work / "libsample.so"
        with self.assertRaisesRegex(ValueError, "versioned"):
            self.link(functions)

    def test_thumb_tail_calls_stay_in_thumb_state(self):
        target = "thumbv7em-none-eabihf"
        self.link("int first(void){return 1;} int second(void){return 2;}", target)
        client = self.compile("client.o", "int first(void); int call(void){return first();}", target)
        library = self.output.with_name(self.output.name + ".link")
        image = self.work / "client"
        for thunk in (False, True):
            subprocess.run(["ld.lld", "-shared", client, library, "-o", image], check=True)
            self.assertEqual(shared_library.ARM_STATE_THUNK in image.read_bytes(), thunk)
            output = self.work / "libclient.so.1"
            if thunk:
                for imports, message in ((shared_library.IMPORTS, "typed"), ({"arm": (22, 0x12)}, "state")):
                    with (mock.patch.object(shared_library, "IMPORTS", imports),
                          self.assertRaisesRegex(ValueError, message)):
                        shared_library.link(self.work, output, [client, library], ["call"])
            else:
                shared_library.link(self.work, output, [client, library], ["call"])
            # Restore the function type to prove that the check sees the thunk.
            data = bytearray(library.read_bytes())
            table, = [s for s in Elf(bytes(data)).sections() if s["type"] == 11]
            for entry in range(table["offset"] + 16, table["offset"] + table["size"], 16):
                data[entry + 12] |= 2
            library.write_bytes(data)

    def test_accepts_constant_data_that_equals_a_thunk(self):
        self.link("static const volatile unsigned word = 0x476044fc;"
                  "int first(void){return word;} int second(void){return 2;}", "thumbv7em-none-eabihf")
        self.assertIn(shared_library.ARM_STATE_THUNK, self.output.read_bytes())

    def test_rejects_imports_that_the_loader_cannot_bind(self):
        self.link("int first(void){return 1;} int second(void){return 2;}")
        library = self.output.with_name(self.output.name + ".link")
        for name, source in {
            "weak": "__attribute__((weak)) int first(void); int call(void){return first();}",
            "address": "int first(void); void *call(void){return (void *)first;}",
        }.items():
            client = self.compile("client.o", source, "x86_64-unknown-linux-gnu")
            with self.subTest(name), self.assertRaises(ValueError):
                shared_library.link(self.work, self.work / "libclient.so.1", [client, library], ["call"])
