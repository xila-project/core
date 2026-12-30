"""Regression checks for Cargo package identity and internal dependency aliases."""

import pathlib
import json
import re
import subprocess
import tomllib
import unittest


ROOT = pathlib.Path(__file__).resolve().parents[2]
UNPREFIXED_PACKAGES = {
    "core/Cargo.toml": "xila",
    "libraries/http/Cargo.toml": "xila_http",
    "libraries/littlefs2_sys/Cargo.toml": "littlefs2-sys",
    "tools/verification_probe/Cargo.toml": "verification_probe",
}


def manifest(path):
    return tomllib.loads(path.read_text())


def package_manifests():
    return {
        path.relative_to(ROOT).as_posix(): manifest(path)["package"]["name"]
        for path in ROOT.rglob("Cargo.toml")
        if ".git" not in path.parts
        and not path.is_relative_to(ROOT / "target")
        and not path.is_relative_to(ROOT / "documentation" / "superpowers")
        and ".superpowers" not in path.parts
        and ".application-src" not in path.parts
        and "node_modules" not in path.parts
        and "package" in manifest(path)
    }


class CargoPackageNames(unittest.TestCase):
    def test_all_repository_packages_have_unique_prefixed_names(self):
        actual = package_manifests()
        duplicates = sorted({name for name in actual.values() if list(actual.values()).count(name) > 1})
        self.assertEqual(duplicates, [], f"duplicate package names: {duplicates}")
        for path, name in actual.items():
            if path in UNPREFIXED_PACKAGES:
                self.assertEqual(name, UNPREFIXED_PACKAGES[path], path)
            else:
                self.assertTrue(name.startswith("xila-"), f"{path} has unprefixed name {name}")

    def test_virtual_workspace_defaults_to_xila_facade(self):
        root = manifest(ROOT / "Cargo.toml")
        self.assertNotIn("package", root)
        metadata = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
            cwd=ROOT, text=True,
        ))
        packages = [p for p in metadata["packages"] if p["name"] == "xila"]
        self.assertEqual(len(packages), 1)
        self.assertEqual(pathlib.Path(packages[0]["manifest_path"]), ROOT / "core/Cargo.toml")
        self.assertEqual(metadata["workspace_default_members"], [packages[0]["id"]])

    def test_facade_and_workspace_libraries_share_version(self):
        root = manifest(ROOT / "Cargo.toml")
        self.assertIn("version", root["workspace"]["package"])
        metadata = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
            cwd=ROOT, text=True,
        ))
        for package in metadata["packages"]:
            path = pathlib.Path(package["manifest_path"]).relative_to(ROOT)
            if path.parts[0] in {"core", "devices", "libraries", "subsystems"}:
                self.assertEqual(manifest(ROOT / path)["package"]["version"], {"workspace": True}, str(path))

    def test_root_workspace_dependency_keys_alias_renamed_packages(self):
        workspace = manifest(ROOT / "Cargo.toml")["workspace"]["dependencies"]

        for key, dependency in workspace.items():
            if "path" not in dependency:
                continue
            target_manifest = ROOT / dependency["path"] / "Cargo.toml"
            target_name = manifest(target_manifest)["package"]["name"]
            self.assertEqual(dependency.get("package", key), target_name, key)

        self.assertEqual(workspace["task"].get("package", "task"), "xila-task")
        self.assertEqual(workspace["graphics"].get("package", "graphics"), "xila-graphics")
        self.assertEqual(workspace["log"].get("package", "log"), "xila-log")

    def test_internal_log_alias_does_not_rename_external_log_dependency(self):
        dependencies = manifest(ROOT / "subsystems/log/Cargo.toml")["dependencies"]

        self.assertEqual(dependencies["log_external"]["package"], "log")
        self.assertEqual(dependencies["log_external"]["version"], "0.4")
        self.assertNotIn("path", dependencies["log_external"])

    def test_cargo_package_selectors_use_current_package_identities(self):
        allowed_names = set(package_manifests().values()) | {"xila-wasm"}  # Applications workspace selector
        selector = re.compile(r"(?:--package(?:=|\s+)|-p\s+)([A-Za-z0-9_-]+)")
        text_suffixes = {".md", ".toml", ".yml", ".yaml", ".sh", ".py", ".rs"}

        for path in ROOT.rglob("*"):
            if ".application-src" in path.parts or "node_modules" in path.parts:
                continue
            if (
                not path.is_file()
                or (
                    path.suffix not in text_suffixes
                    and not path.name.startswith("Dockerfile")
                )
                or ".git" in path.parts
                or ".superpowers" in path.parts
                or path.is_relative_to(ROOT / "target")
                or path.is_relative_to(ROOT / "documentation" / "superpowers")
            ):
                continue
            for line_number, line in enumerate(path.read_text(errors="ignore").splitlines(), 1):
                if "cargo" not in line:
                    continue
                for match in selector.finditer(line):
                    self.assertIn(
                        match.group(1),
                        allowed_names,
                        f"stale Cargo package selector {match.group(1)!r} at {path}:{line_number}",
                    )

    def test_core_production_graph_does_not_depend_on_other_repositories(self):
        tree = subprocess.check_output(
            ["cargo", "tree", "--locked", "-p", "xila", "-e", "normal"], cwd=ROOT, text=True
        )
        self.assertNotIn("xila-project/applications", tree.lower())
        self.assertNotIn("xila-project/platforms", tree.lower())

    def test_xila_packages_have_one_resolved_identity(self):
        metadata = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=ROOT, text=True
        ))
        ids = {}
        for package in metadata["packages"]:
            name = package["name"]
            if name == "xila" or name.startswith("xila-"):
                ids.setdefault(name, set()).add(package["id"])
        self.assertFalse({name: entries for name, entries in ids.items() if len(entries) != 1})

if __name__ == "__main__":
    unittest.main()
