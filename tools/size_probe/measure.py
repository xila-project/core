"""Build the Core size probe and compare ELF section sizes with its baseline."""

import argparse
import json
import os
from pathlib import Path
from shlex import join
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "tools/size_probe/Cargo.toml"
BASELINE = MANIFEST.with_name("baseline.json")
TARGET = "thumbv7em-none-eabihf"
PROFILE = "release-embedded"
FEATURE_SETS = {"default": [], "graphics": ["--features", "graphics"]}
SECTIONS = (".text", ".rodata", ".data", ".bss")
FLASH_LIMIT = 1024


def llvm_size() -> Path:
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
    version = subprocess.check_output(["rustc", "-vV"], text=True)
    host = next(line[6:] for line in version.splitlines() if line.startswith("host: "))
    tool = Path(sysroot) / "lib" / "rustlib" / host / "bin" / "llvm-size"
    if not tool.is_file():
        raise SystemExit(f"Cannot find {tool}. Run the probe through mise.")
    return tool


def section_sizes(tool: Path, binary: Path) -> dict[str, int]:
    output = subprocess.check_output([tool, "-A", binary], text=True)
    sizes = dict.fromkeys(SECTIONS, 0)
    for line in output.splitlines():
        fields = line.split()
        if fields and fields[0] in sizes:
            sizes[fields[0]] += int(fields[1])
    if sizes[".text"] == 0:
        raise SystemExit(f"Missing executable code in {binary}.")
    return sizes


def measure() -> dict[str, dict[str, int]]:
    tool = llvm_size()
    target_directory = Path(os.environ.get("CARGO_TARGET_DIR", "target/size-probe"))
    binary = ROOT / target_directory / TARGET / PROFILE / "xila-core-size-probe"
    cargo = "cargo"
    environment = os.environ.copy()
    if environment.get("XILA_MBX") == "1":
        cargo = "mbx"
        environment["MBX_CARGO_SHIM_MODE"] = "1"
    cargo_home = Path(environment.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    # Panic locations and C file names can appear in the measured sections.
    flags = [
        "-C", "link-arg=--entry=probe",
        f"--remap-path-prefix={ROOT}=/xila-core",
        f"--remap-path-prefix={cargo_home}=/cargo",
    ]
    environment["CC_SHELL_ESCAPED_FLAGS"] = "1"
    environment["CFLAGS_thumbv7em_none_eabihf"] = join([
        f"-ffile-prefix-map={ROOT}=/xila-core",
        f"-ffile-prefix-map={cargo_home}=/cargo",
    ])
    result = {}
    for name, features in FEATURE_SETS.items():
        print(f"Linking {name} for {TARGET}.", flush=True)
        subprocess.run(
            [
                cargo,
                "build",
                "--locked",
                "--manifest-path", MANIFEST,
                "--target-dir", target_directory,
                "--target", TARGET,
                "--profile", PROFILE,
                "--config", f"target.{TARGET}.rustflags={json.dumps(flags)}",
                *features,
            ],
            cwd=ROOT,
            env=environment,
            check=True,
        )
        result[name] = section_sizes(tool, binary)
    return result


def read_baseline() -> dict[str, dict[str, int]]:
    baseline = json.loads(BASELINE.read_text(encoding="utf-8"))
    profiles = baseline["profiles"]
    if (
        baseline["target"] != TARGET
        or baseline["profile"] != PROFILE
        or profiles.keys() != FEATURE_SETS.keys()
        or any(
            sizes.keys() != set(SECTIONS)
            or any(type(size) is not int or size < 0 for size in sizes.values())
            or sizes[".text"] == 0
            for sizes in profiles.values()
        )
    ):
        raise SystemExit("Invalid size baseline. Check the target, profile and section sizes.")
    return profiles


def totals(sections: dict[str, int]) -> tuple[int, int]:
    text, read_only, data, zeroed = (sections[section] for section in SECTIONS)
    return text + read_only + data, data + zeroed


def table(current: dict, baseline: dict) -> tuple[str, bool]:
    rows = [
        "| Feature set | Region | Baseline (bytes) | Current (bytes) | Difference (bytes) |",
        "| --- | --- | ---: | ---: | ---: |",
    ]
    failed = False
    for name, sizes in current.items():
        previous = baseline[name]
        old_flash, old_ram = totals(previous)
        flash, ram = totals(sizes)
        failed |= flash - old_flash > FLASH_LIMIT or ram > old_ram
        for region, old, new in [
            *((section, previous[section], sizes[section]) for section in SECTIONS),
            ("Flash", old_flash, flash),
            ("Static RAM", old_ram, ram),
        ]:
            rows.append(f"| {name} | {region} | {old} | {new} | {new - old:+} |")
    return "\n".join(rows), failed


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--update-baseline", action="store_true")
    arguments = parser.parse_args()
    baseline = None if arguments.update_baseline else read_baseline()
    current = measure()
    if baseline is None:
        content = {"target": TARGET, "profile": PROFILE, "profiles": current}
        BASELINE.write_text(json.dumps(content, indent=2) + "\n", encoding="utf-8")
        print(f"Updated {BASELINE.relative_to(ROOT)}.")
        return 0

    report, failed = table(current, baseline)
    print(report)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with Path(summary).open("a", encoding="utf-8") as file:
            file.write(f"## Core size probe\n\n{report}\n")
    if failed:
        print(
            f"Size gate failed. The limit is {FLASH_LIMIT} bytes of flash growth and "
            "no static RAM growth per feature set. Explain each intentional baseline "
            "update in the pull request body.",
            file=sys.stderr,
        )
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
