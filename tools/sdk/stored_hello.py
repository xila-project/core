"""Link the C and Rust hello examples for the stored-image loader test."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess

import build
from check_elf import Elf


def finish(path):
    # LLD lacks GNU ld's READONLY output section attribute. Only clear SHF_WRITE
    # on linker metadata and relocated constants after --apply-dynamic-relocs.
    image = bytearray(path.read_bytes())
    elf = Elf(image)
    sections = list(elf.sections())
    names = sections[elf.shstrndx]["offset"]
    for index, section in enumerate(sections):
        start = names + section["name"]
        name = bytes(image[start:image.index(0, start)])
        if name in (b".got", b".dynamic", b".data.rel.ro"):
            image[elf.shoff + index * elf.shentsize + 8] &= ~1
    path.write_bytes(image)


def link(target, output):
    sdk = build.sdk_directory(target)
    output.mkdir(parents=True, exist_ok=True)
    script = output / "stored.ld"
    source = build.LOADER_POLICY_DIRECTORY / "fixtures/stored.ld"
    script.write_text(source.read_text().replace(" (READONLY)", ""))
    address = "0x10001" if target.startswith("thumb") else "0x10000"
    arguments = ["-pie", "--no-dynamic-linker", "-Bsymbolic", "--apply-dynamic-relocs",
                 "--gc-sections", "--build-id=none", "-z", "max-page-size=16",
                 "--defsym=EXECUTION_BASE=0x82000", "--defsym=DATA_BASE=0x82000",
                 "--defsym=XILA_CURRENT_STARTUP=" + address, "-T", script]

    # Use the runtime without the default RAM linker script.
    cargo = os.environ.get("CARGO", "cargo")
    subprocess.run([cargo, "rustc", "--release", "--locked", "--no-default-features",
                    "--target", target, "--target-dir", output, "--",
                    *(f"-Clink-arg={arg}" for arg in arguments)],
                   cwd=build.SDK_SOURCE / "sdk/rust/hello", check=True)
    release = output / target / "release"
    shutil.copyfile(release / "xila-rust-hello", output / "rust.elf")
    finish(output / "rust.elf")

    build.run([*build.compiler_command(target), *build.COMMON_FLAGS, "-nostdinc",
               "-isystem", sdk / "include/posix", "-isystem", sdk / "include",
               "-isystem", build.compiler_include_dir(target), "-c",
               sdk / "share/xila/example/hello/hello.c", "-o", output / "hello.o"])
    # The Rust build supplies the same target's compiler helpers.
    runtime, = release.rglob("libcompiler_builtins-*.rlib")
    for name in ("c", "writable"):
        image = output / f"{name}.elf"
        extra = []
        if name == "writable":
            source = output / "static.c"
            source.write_text("volatile int counter = 1;\n")
            build.run([*build.compiler_command(target), "-c", source, "-o", output / "static.o"])
            extra = ["-u", "counter", output / "static.o"]
        build.run([build.find_tool("ld.lld"), *arguments, sdk / "lib/crt0.o",
                   output / "hello.o", *extra, "-L", sdk / "lib", "-lxila_posix",
                   "-lxila", "-lc", runtime, "-o", image])
        finish(image)
    if target.startswith("riscv"):
        for name in ("c.elf", "rust.elf"):
            build.verify_riscv_architecture(output / name, target)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--target", help="one 32-bit Arm or RISC-V SDK target")
    arguments = parser.parse_args()
    for target in ([arguments.target] if arguments.target else
                   ["thumbv7em-none-eabihf", "riscv32imac-unknown-none-elf"]):
        link(target, arguments.output.resolve() / target)
