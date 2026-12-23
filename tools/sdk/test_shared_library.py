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

    def link(self, source, target="x86_64-unknown-linux-gnu"):
        (self.work / "sdk.json").write_text(json.dumps({
            "target": target, "data_alignment": 16, "abi": "0.1",
        }))
        library = self.work / "library.o"
        subprocess.run(["clang", "--target=" + target.replace("riscv32imac", "riscv32"), "-Os", "-fPIC", "-c", "-x", "c",
                        "-", "-o", library], input=source, text=True, check=True)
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
