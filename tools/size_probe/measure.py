"""Build the Core size probe and compare ELF section sizes with its baseline."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
from shlex import join
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import urllib.request


ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "tools/size_probe/Cargo.toml"
BASELINE = MANIFEST.with_name("baseline.json")
TARGET = "thumbv7em-none-eabihf"
PROFILE = "release-embedded"
FEATURE_SETS = {
    "default": [],
    "graphics": ["--features", "graphics"],
    "multicast_dns": ["--features", "multicast_dns"],
}
CONSOLE_FEATURE_SETS = {
    "default": [],
    "console_protocol": ["--features", "console_protocol"],
    "console_protocol_debugging": ["--features", "console_protocol_debugging"],
}
LOG_RING_FEATURE_SETS = {
    "default": [],
    "log_ring": ["--features", "log_ring"],
}
CAPTURE_FEATURE_SETS = {
    "graphics": FEATURE_SETS["graphics"],
    "graphics_capture": ["--features", "graphics_capture"],
}
KEYBOARD_FEATURE_SETS = {
    name: ["--features", ",".join(["keyboard", *(f"xila/graphics_{name}" for name in features)])]
    for name, features in {
        "keyboard": [],
        "glyphs": ["glyphs_french", "glyphs_german"],
        "accents": ["glyphs_french", "glyphs_german", "keyboard_accents"],
        "azerty": ["glyphs_german", "keyboard_azerty"],
        "azerty_qwertz": ["keyboard_azerty", "keyboard_qwertz"],
    }.items()
}
SECTIONS = (".text", ".rodata", ".data", ".bss")
# Measured .text variance across build environments is at most 424 bytes
# (tools/size_probe/README.md, Core #1065), while .rodata, .data and .bss are
# exact. The same 1,024-byte limit applies below the baseline so a stale
# baseline cannot hide later growth.
FLASH_LIMIT = 1024
BASELINE_INSTRUCTIONS = (
    "If the change is intentional, copy the new JSON from the job summary "
    "(or run `mise run size:update-baseline` locally) into "
    "`tools/size_probe/baseline.json`, and add `Size baseline update: <reason>` "
    "to the pull request body."
)


def pull_request_description() -> str:
    """Read the present description of the pull request from the GitHub API.

    The event of a run holds the description of its start. A rerun of the
    failed job must see a later edit.
    """
    number = os.environ.get("SIZE_PROBE_PULL_REQUEST")
    if not number:
        return ""
    url = (
        f"{os.environ.get('GITHUB_API_URL', 'https://api.github.com')}/repos/"
        f"{os.environ['GITHUB_REPOSITORY']}/pulls/{number}"
    )
    headers = {"Accept": "application/vnd.github+json"}
    if token := os.environ.get("GITHUB_TOKEN"):
        headers["Authorization"] = f"Bearer {token}"
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=30) as response:
        return json.load(response)["body"] or ""


def check_baseline_update(base: str) -> None:
    result = subprocess.run(
        ["git", "diff", "--quiet", "--no-ext-diff", base, "HEAD", "--", BASELINE.relative_to(ROOT)],
        cwd=ROOT,
    )
    if result.returncode not in (0, 1):
        result.check_returncode()
    if result.returncode == 0:
        return
    marker = "Size baseline update: "
    if not any(
        line.startswith(marker) and line[len(marker):].strip() not in ("", "<reason>")
        for line in pull_request_description().splitlines()
    ):
        raise SystemExit(
            "The size baseline changed. Add `Size baseline update: <reason>` "
            "to the pull request body, then run the failed job again."
        )


def install_clang(target_directory: Path) -> Path:
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise SystemExit("The pinned size probe compiler requires x86-64 Linux.")

    pins = tomllib.loads((ROOT / "mise.toml").read_text(encoding="utf-8"))["vars"]
    version = pins["size_probe_clang_version"]
    digest = pins["size_probe_clang_sha256"]
    name = f"LLVM-{version}-Linux-X64"
    installation = target_directory / f"{name}-{digest}"
    compiler = installation / "bin/clang"
    if compiler.is_file():
        return compiler

    target_directory.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target_directory) as work:
        staging = Path(work)
        archive = staging / f"{name}.tar.xz"
        url = f"https://github.com/llvm/llvm-project/releases/download/llvmorg-{version}/{archive.name}"
        print(f"Downloading {archive.name}.", flush=True)
        subprocess.run(
            ["curl", "--fail", "--location", "--silent", "--show-error", "--retry", "3",
             "--connect-timeout", "15", "--max-time", "600", "--output", archive, url],
            check=True,
        )
        with archive.open("rb") as source:
            actual_digest = hashlib.file_digest(source, "sha256").hexdigest()
        if actual_digest != digest:
            raise SystemExit(f"Compiler archive checksum is {actual_digest}. Expected {digest}.")
        with tarfile.open(archive, "r:xz") as source:
            # Keep Clang, libclang and the Clang resource headers.
            files = (
                entry for entry in source
                if re.fullmatch(
                    r"[^/]+/(bin/clang(?:-[0-9]+)?|lib/libclang\.so(?:\.[^/]+)?|"
                    r"lib/clang/[^/]+/include/.+)",
                    entry.name,
                )
            )
            source.extractall(staging, members=files, filter="data")
        try:
            (staging / name).rename(installation)
        except OSError:
            if not compiler.is_file():
                raise
    return compiler


def llvm_size(version: str) -> Path:
    sysroot = subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip()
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


def measure(
    compiler: Path, tool: Path, target_directory: Path, feature_sets: dict[str, list[str]]
) -> dict[str, dict[str, int]]:
    binary = target_directory / TARGET / PROFILE / "xila-core-size-probe"
    cargo = "cargo"
    environment = os.environ.copy()
    environment["CC_thumbv7em_none_eabihf"] = str(compiler)
    environment["CLANG_PATH"] = str(compiler)
    environment["LIBCLANG_PATH"] = str(compiler.parent.parent / "lib/libclang.so")
    environment["PATH"] = f"{compiler.parent}{os.pathsep}{environment['PATH']}"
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
    for name, features in feature_sets.items():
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


def limit_failures(current: dict, baseline: dict) -> tuple[list[str], list[str]]:
    """Return human-readable growth and too-large-baseline failures."""
    grown = []
    smaller = []
    for name, sizes in current.items():
        old_flash, old_ram = totals(baseline[name])
        flash, ram = totals(sizes)
        if flash - old_flash > FLASH_LIMIT:
            grown.append(
                f"{name} flash grew from {old_flash} to {flash} bytes ({flash - old_flash:+} bytes)"
            )
        elif old_flash - flash > FLASH_LIMIT:
            smaller.append(
                f"{name} flash is {old_flash - flash} bytes below the baseline "
                f"(baseline {old_flash}, current {flash} bytes)"
            )
        if ram > old_ram:
            grown.append(
                f"{name} static RAM grew from {old_ram} to {ram} bytes ({ram - old_ram:+} bytes)"
            )
        elif ram < old_ram:
            smaller.append(
                f"{name} static RAM is {old_ram - ram} bytes below the baseline "
                f"(baseline {old_ram}, current {ram} bytes)"
            )
    return grown, smaller


def failure_message(grown: list[str], smaller: list[str]) -> str:
    """Format the failure message for the size gate."""
    lines = []
    if grown:
        lines.append(
            f"Size gate failed. The limit is {FLASH_LIMIT} bytes of flash growth and "
            "no static RAM growth per feature set."
        )
        lines.extend(f"- {entry}" for entry in grown)
    if smaller:
        lines.append(
            "Size baseline is too large and hides later growth. Flash must be within "
            f"{FLASH_LIMIT} bytes below the baseline and static RAM must match the baseline."
        )
        lines.extend(f"- {entry}" for entry in smaller)
    if lines:
        lines.append(BASELINE_INSTRUCTIONS)
    return "\n".join(lines)


def table(current: dict, baseline: dict) -> tuple[str, bool]:
    rows = [
        "| Feature set | Region | Baseline (bytes) | Current (bytes) | Difference (bytes) |",
        "| --- | --- | ---: | ---: | ---: |",
    ]
    grown, smaller = limit_failures(current, baseline)
    failed = bool(grown or smaller)
    for name, sizes in current.items():
        previous = baseline[name]
        old_flash, old_ram = totals(previous)
        flash, ram = totals(sizes)
        for region, old, new in [
            *((section, previous[section], sizes[section]) for section in SECTIONS),
            ("Flash", old_flash, flash),
            ("Static RAM", old_ram, ram),
        ]:
            rows.append(f"| {name} | {region} | {old} | {new} | {new - old:+} |")
    return "\n".join(rows), failed


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--update-baseline", action="store_true")
    mode.add_argument("--console-protocol", action="store_true")
    mode.add_argument("--graphics-capture", action="store_true")
    mode.add_argument("--heap-statistics", action="store_true")
    mode.add_argument("--http-server", action="store_true")
    mode.add_argument("--keyboard", action="store_true")
    mode.add_argument("--log-ring", action="store_true")
    mode.add_argument("--services", action="store_true")
    mode.add_argument("--tcp-client-device", action="store_true")
    mode.add_argument("--mqtt", action="store_true")
    mode.add_argument("--multicast-dns-services", action="store_true")
    mode.add_argument("--native-stored-image", action="store_true")
    mode.add_argument("--code-store", action="store_true")
    mode.add_argument("--volume-statistics", action="store_true")
    arguments = parser.parse_args()
    comparison = None
    if arguments.console_protocol:
        comparison = CONSOLE_FEATURE_SETS
    elif arguments.graphics_capture:
        comparison = CAPTURE_FEATURE_SETS
    elif arguments.keyboard:
        comparison = KEYBOARD_FEATURE_SETS
    elif arguments.log_ring:
        comparison = LOG_RING_FEATURE_SETS
    elif arguments.heap_statistics:
        comparison = {"default": [], "heap_statistics": ["--features", "heap_statistics"]}
    elif arguments.http_server:
        comparison = {"default": [], "http_server": ["--features", "http_server"]}
    elif arguments.services:
        comparison = {
            "default": [],
            "services": ["--features", "services"],
            "log_ring and services": ["--features", "log_ring,services"],
            "services_log": ["--features", "services_log"],
        }
    elif arguments.tcp_client_device:
        comparison = {"default": [], "tcp_client_device": ["--features", "tcp_client_device"]}
    elif arguments.mqtt:
        comparison = {
            "default": [],
            "mqtt": ["--features", "mqtt"],
            "mqtt_last_will": ["--features", "mqtt_last_will"],
            "multicast_dns_lookup": ["--features", "multicast_dns_lookup"],
        }
    elif arguments.multicast_dns_services:
        comparison = {
            "multicast_dns": FEATURE_SETS["multicast_dns"],
            "multicast_dns_services": ["--features", "multicast_dns_services"],
        }
    elif arguments.native_stored_image:
        comparison = {
            "default": [],
            "code_store": ["--features", "code_store"],
            "native_loader": ["--features", "native_loader"],
            "code_store and native_loader": ["--features", "code_store,native_loader"],
            "native_stored_image": ["--features", "native_stored_image"],
            "install_native_image": ["--features", "install_native_image"],
            "native_executables": ["--features", "native_executables"],
            "native_stored_executables": ["--features", "native_stored_executables"],
        }
    elif arguments.code_store:
        comparison = {"default": [], "code_store": ["--features", "code_store"]}
    elif arguments.volume_statistics:
        comparison = {"default": [], "volume_statistics": ["--features", "volume_statistics"]}
    check_baseline = not arguments.update_baseline and comparison is None
    if check_baseline and (base := os.environ.get("SIZE_PROBE_BASE")):
        check_baseline_update(base)
    baseline = read_baseline() if check_baseline else None
    target_directory = ROOT / Path(os.environ.get("CARGO_TARGET_DIR", "target/size-probe"))
    target_directory = target_directory.resolve()
    compiler = install_clang(target_directory)
    rust_version = subprocess.check_output(["rustc", "-vV"], text=True).strip()
    clang_version = subprocess.check_output([compiler, "--version"], text=True).strip()
    versions = f"{rust_version}\n{clang_version}"
    print(versions, flush=True)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with Path(summary).open("a", encoding="utf-8") as file:
            file.write(f"## Core size probe\n\n```text\n{versions}\n```\n\n")
    current = measure(compiler, llvm_size(rust_version), target_directory, comparison or FEATURE_SETS)
    if comparison is not None:
        reference = current[next(iter(comparison))]
        report, _ = table(current, dict.fromkeys(current, reference))
        print(report)
        return 0
    content = {"target": TARGET, "profile": PROFILE, "profiles": current}
    if baseline is None:
        BASELINE.write_text(json.dumps(content, indent=2) + "\n", encoding="utf-8")
        print(f"Updated {BASELINE.relative_to(ROOT)}.")
        return 0

    report, failed = table(current, baseline)
    print(report)
    if summary:
        with Path(summary).open("a", encoding="utf-8") as file:
            file.write(f"{report}\n\n")
            file.write(
                "## Baseline JSON\n\n"
                "To record the sizes measured by this job as the new baseline, copy "
                "this JSON into `tools/size_probe/baseline.json`:\n\n"
                f"```json\n{json.dumps(content, indent=2)}\n```\n"
            )
    if failed:
        grown, smaller = limit_failures(current, baseline)
        print(failure_message(grown, smaller), file=sys.stderr)
        # The merge queue adds the decreases of several pull requests. No single
        # one can record the sum before the merge, so there and on `main` only growth
        # is a failure.
        event = os.environ.get("GITHUB_EVENT_NAME", "pull_request")
        return int(bool(grown) or event == "pull_request")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
