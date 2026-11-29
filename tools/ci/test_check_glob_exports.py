import pathlib
import subprocess
import sys
import tempfile
import unittest


SCRIPT = pathlib.Path(__file__).with_name("check_glob_exports.py")


class GlobExportCheck(unittest.TestCase):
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
