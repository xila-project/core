"""Link an immutable Xila library and its build-time ELF import library."""

import argparse
import json
from pathlib import Path
import re
import struct
import subprocess
import tempfile

from check_elf import (Elf, ET_DYN, PF_W, PF_X, PT_DYNAMIC, PT_LOAD, PT_NOTE,
                       SHT_DYNSYM, SHT_REL, SHT_RELA, XILA_NOTE_NAME, flags_problem)

# The jump slot relocation of each machine and the symbol information of an import.
IMPORTS = {"x86_64": (7, 0x12), "aarch64": (1026, 0x12), "arm": (22, 0x10), "riscv": (5, 0x12)}
# The end of the LLD thunk that enters the Arm state: `add r12, pc` and `bx r12`.
ARM_STATE_THUNK = bytes.fromhex("fc446047")


def identifier(name):
    """FNV-1a over the symbol, separator and interface version (decision 0398)."""
    value = 0xcbf29ce484222325
    for byte in name.encode("ascii") + b"\0" + b"1":
        value = (value ^ byte) * 0x100000001b3 & 0xffffffffffffffff
    return value


def exports(names):
    symbols = {}
    for name in names:
        if not re.fullmatch(r"[a-zA-Z_][a-zA-Z_0-9]*", name):
            raise ValueError(f"invalid export name: {name}")
        key = identifier(name)
        if key in symbols:
            raise ValueError(f"duplicate identifier for {symbols[key]} and {name}")
        symbols[key] = name
    if not symbols:
        raise ValueError("the library needs at least one export")
    return sorted(symbols.items())


def script(symbols, version, wide, alignment):
    # The linker supplies final virtual addresses, including the Thumb bit.
    addresses = "QUAD" if wide else "LONG"
    size = len(symbols) * (16 if wide else 12)
    return f"""
PHDRS {{
  metadata PT_LOAD FLAGS(4);
  code PT_LOAD FLAGS(5);
  dynamic PT_DYNAMIC FLAGS(4);
  notes PT_NOTE FLAGS(4);
}}
SECTIONS {{
  . = 0;
  .note.xila : ALIGN(4) {{
    LONG(5) LONG(4) LONG(1) LONG(0x414c4958) LONG(0) LONG({version})
    LONG(5) LONG({size}) LONG(3) LONG(0x414c4958) LONG(0)
    {' '.join(f'QUAD({key})' for key, _ in symbols)}
    {' '.join(f'{addresses}({name})' for _, name in symbols)}
  }} :metadata :notes
  .dynsym : {{ *(.dynsym) }} :metadata
  .gnu.hash : {{ *(.gnu.hash) }} :metadata
  .dynstr : {{ *(.dynstr) }} :metadata
  .rodata : {{ *(.rodata .rodata.* .srodata .srodata.*) }} :metadata
  .rel.plt : {{ *(.rel.plt) }} :metadata
  .rela.plt : {{ *(.rela.plt) }} :metadata
  .got.plt : {{ *(.got.plt) }} :metadata
  .dynamic : {{ *(.dynamic) }} :metadata :dynamic
  . = ALIGN({alignment});
  .text : {{ *(.text .text.* .plt .plt.*) }} :code
  /DISCARD/ : {{ *(.ARM.exidx* .ARM.extab* .eh_frame* .comment .note.GNU-stack) }}
}}
"""


def without_types(image):
    """Clear the symbol types of an Arm import library.

    LLD treats an imported function with address 0 as Arm-state code. It sends a tail
    call to such a function through a thunk that clears the Thumb bit, and the processor
    faults. Without a type, LLD branches directly to the Thumb linkage table.
    """
    image = bytearray(image)
    for section in Elf(bytes(image)).sections():
        if section["type"] == SHT_DYNSYM:
            for entry in range(section["offset"], section["offset"] + section["size"], 16):
                image[entry + 12] &= 0xf0
    return image


def verify(image, symbols, version, target, float_abi):
    elf = Elf(image)
    segments = list(elf.segments())
    machine = "arm" if target.startswith("thumb") else target.split("-")[0]
    if machine.startswith("riscv32"):
        machine = "riscv"
    kinds = [segment["type"] for segment in segments]
    # LLD adds PT_RISCV_ATTRIBUTES for the required architecture attributes.
    if machine == "riscv" and 0x70000003 in kinds:
        kinds.remove(0x70000003)
    if (elf.type != ET_DYN or elf.entry or elf.arch != machine
            or elf.is64 != (machine in ("x86_64", "aarch64"))
            or sorted(kinds) != sorted([PT_LOAD, PT_LOAD, PT_DYNAMIC, PT_NOTE])):
        raise ValueError("invalid shared library layout or target")
    if problem := flags_problem(elf, float_abi, compressed=True, embedded=False):
        raise ValueError(problem)
    code, = [segment for segment in segments
             if segment["type"] == PT_LOAD and segment["flags"] & PF_X]
    if any(segment["flags"] & PF_W or segment["memsz"] != segment["filesz"]
           for segment in segments):
        raise ValueError("writable or uninitialized library segment")
    sections = list(elf.sections())
    strings = sections[elf.shstrndx]["offset"]
    for section in sections:
        start = strings + section["name"]
        name = image[start:image.index(b"\0", start)]
        if name in (b".rel.plt", b".rela.plt"):
            table, = [other for other in sections if other["type"] == SHT_DYNSYM]
            size, field = (24, 4) if elf.is64 else (16, 12)
            if any((kind, image[table["offset"] + symbol * size + field]) != IMPORTS[machine]
                   for kind, symbol in elf.relocations(section)):
                raise ValueError("library imports a weak, indirect or typed Thumb function")
        if name in (b".got.plt", b".rel.plt", b".rela.plt"):
            continue
        # SHF_WRITE and SHF_TLS also catch orphan sections assigned to a read-only segment.
        if section["size"] and (section["type"] in (SHT_REL, SHT_RELA, 14, 15, 16)
                                or section["type"] != 6 and section["flags"] & 0x401):
            raise ValueError("library contains relocations, lifecycle arrays or writable storage")
    # Constant data can hold the same bytes, so read the code segment only.
    if machine == "arm" and ARM_STATE_THUNK in image[code["offset"]:code["offset"] + code["filesz"]]:
        raise ValueError("a tail call leaves the Thumb state")
    notes, = [segment for segment in segments if segment["type"] == PT_NOTE]
    records = list(elf.notes(notes))
    if (len(records) != 2 or records[0] != (XILA_NOTE_NAME, 1, struct.pack("<I", version))
            or records[1][:2] != (XILA_NOTE_NAME, 3)):
        raise ValueError("invalid library notes")
    count = len(symbols)
    values = struct.unpack(f"<{count}Q{count}{'Q' if elf.is64 else 'I'}", records[1][2])
    if list(values[:count]) != [key for key, _ in symbols]:
        raise ValueError("invalid export identifiers")
    for address in values[count:]:
        if machine == "arm":
            if not address & 1:
                raise ValueError("expected a Thumb function")
            address &= ~1
        if not code["vaddr"] <= address < code["vaddr"] + code["filesz"]:
            raise ValueError("export outside the code segment")


def link(sdk, output, objects, names, linker="ld.lld"):
    manifest = json.loads((sdk / "sdk.json").read_text())
    target = manifest["target"]
    if target.startswith("xtensa"):
        raise ValueError("Xtensa library literals need separate validation (Core #701)")
    if target.startswith(("thumbv6m", "thumbv8m.base")):
        raise ValueError("LLD has no Thumb linkage table for this target")
    if not re.fullmatch(r"lib[A-Za-z0-9_]+\.so\.1", output.name):
        raise ValueError("use a versioned library name such as libsample.so.1")
    major, minor = map(int, manifest["abi"].split("."))
    version = major << 16 | minor
    symbols = exports(names)
    wide = target.startswith(("x86_64", "aarch64"))
    common = [linker, "-shared", "-Bsymbolic", "-z", "defs", "-z", "max-page-size=16",
              "--hash-style=gnu", "--build-id=none", "-soname", output.name, *objects]
    with tempfile.TemporaryDirectory(dir=output.parent) as directory:
        work = Path(directory)
        layout = work / "library.ld"
        layout.write_text(script(symbols, version, wide, manifest["data_alignment"]))
        policy = work / "exports"
        policy.write_text("{ global: " + "; ".join(names) + "; local: *; };")
        # Consumers link against the ordinary symbols. Only the compact file is installed.
        subprocess.run([*common, "--version-script", policy, "--no-undefined-version",
                        "-o", work / "import"], check=True)
        policy.write_text("{ local: *; };")
        subprocess.run([*common, "--version-script", policy, "-T", layout, "-s",
                        "-o", work / "library"], check=True)
        verify((work / "library").read_bytes(), symbols, version, target, manifest["float_abi"])
        if target.startswith("thumb"):
            (work / "import").write_bytes(without_types((work / "import").read_bytes()))
        (work / "import").replace(output.with_name(output.name + ".link"))
        (work / "library").replace(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--export", action="append", required=True, dest="names")
    parser.add_argument("objects", type=Path, nargs="+")
    arguments = parser.parse_args()
    try:
        link(Path(__file__).resolve().parents[1], arguments.output, arguments.objects, arguments.names)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
