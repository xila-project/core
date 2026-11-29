import pathlib
import subprocess
import sys
import tempfile
import unittest


SCRIPT = pathlib.Path(__file__).with_name("check_glob_exports.py")


class GlobExportCheck(unittest.TestCase):
    def scan(self, files):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            subprocess.run(["git", "init", "-q", directory], check=True)
            script = root / SCRIPT.name
            script.write_bytes(SCRIPT.read_bytes())
            script.with_suffix(".allow").touch()

            for name, contents in files.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(contents)

            subprocess.run(["git", "add", "--", *files], cwd=root, check=True)
            return subprocess.run(
                [sys.executable, "-I", str(script)], cwd=root, capture_output=True, text=True
            )

    def test_excludes_each_generated_path(self):
        result = self.scan({
            "libraries/time_zone/src/generated/mod.rs": b"pub use generated::*;",
            "libraries/abi/application/sdk/rust/xila-sys/src/bindings.rs":
                b"pub use bindings::*;",
            "libraries/abi/application/sdk/rust/xila-sys/src/graphics/generated.rs":
                b"pub use generated::*;",
        })
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stdout, "")

    def test_skips_macro_definitions_and_keeps_source_line_numbers(self):
        result = self.scan({"macros.rs": (
            b"macro_rules /* comment */ ! example {\n"
            b"    () => {{ let text = r#\"}\"#; pub use nested::*; }};\n"
            b"}\n"
            b"macro_rules! group [() => { pub use square::*; }];\n"
            b"macro_rules! group (() => { pub use parentheses::*; });\n"
            b"pub macro future($pattern:pat) { pub use modern::*; }\n"
            b"macro short { () => { pub use shorthand::*; } }\n"
            b"cfg_if! { if #[cfg(unix)] { pub use invoked::*; } }\n"
            b"mod example { pub use outside::*; }\n"
        )})
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(result.stdout.splitlines(), [
            "macros.rs:8: public glob re-export: pub use invoked::*;",
            "macros.rs:9: public glob re-export: pub use outside::*;",
        ])

    def test_reports_non_utf8_source_and_continues(self):
        result = self.scan({
            "broken.rs": bytes([255]),
            "tracked.rs": b"pub use following::*;",
        })
        self.assertEqual(result.returncode, 1)
        self.assertIn("broken.rs: invalid UTF-8", result.stderr)
        self.assertNotIn("Traceback", result.stderr)
        self.assertEqual(
            result.stdout.strip(),
            "tracked.rs:1: public glob re-export: pub use following::*;",
        )

    def test_reports_new_public_globs_in_tracked_sources(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            subprocess.run(["git", "init", "-q", directory], check=True)
            script = root / SCRIPT.name
            script.write_bytes(SCRIPT.read_bytes())
            script.with_suffix(".allow").write_text("tracked.rs allowed::*\n")

            tracked = root / "tracked.rs"
            tracked.write_text(
                "pub use allowed::*;\n"
                "use private::*;\n"
                "pub(crate) use restricted::*;\n"
                "pub use named::Item;\n"
                "/* outer /* nested */ pub use commented::*; */\n"
                'const EXAMPLE: &str = r#"pub use example::*;"#;\n'
            )
            generated = root / "libraries/time_zone/src/generated/mod.rs"
            generated.parent.mkdir(parents=True)
            generated.write_text("pub use generated::*;\n")
            (root / "untracked.rs").write_text("pub use untracked::*;\n")
            subprocess.run(
                ["git", "add", "tracked.rs", str(generated)], cwd=root, check=True
            )

            command = [sys.executable, "-I", str(script)]
            subprocess.run(command, cwd=root, check=True, capture_output=True)
            with tracked.open("a") as source:
                source.write(
                    "pub /* comment */ use\n"
                    "    added::{Item, nested::*};\n"
                    "pub use allowed::*;\n"
                    "pub use::root::*;\n"
                )
            result = subprocess.run(command, cwd=root, capture_output=True, text=True)
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertEqual(result.stdout.splitlines(), [
                "tracked.rs:7: public glob re-export: pub use added::{Item,nested::*};",
                "tracked.rs:9: public glob re-export: pub use allowed::*;",
                "tracked.rs:10: public glob re-export: pub use ::root::*;",
            ])
