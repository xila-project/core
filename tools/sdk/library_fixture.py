"""Build the native loader's dependency chain with the SDK link commands."""

import json
from pathlib import Path
import subprocess
import sys

from check_elf import host_xila_version
from shared_library import link

HOST = "x86_64-unknown-linux-gnu"
TARGETS = {
    HOST: ([], None, 4096),
    "thumbv7em-none-eabihf": (["--target=thumbv7em-none-eabihf", "-mcpu=cortex-m4"], "hard", 16),
    "riscv32imac-unknown-none-elf": (
        ["--target=riscv32-unknown-none-elf", "-march=rv32imac", "-mabi=ilp32"], "soft", 16),
}
work = Path(sys.argv[1])
target = sys.argv[2] if len(sys.argv) > 2 else HOST
flags, float_abi, alignment = TARGETS[target]
work.mkdir(parents=True, exist_ok=True)
root = Path(__file__).resolve().parents[2] / "libraries/abi/application"
(work / "sdk.json").write_text(json.dumps({
    "target": target, "abi": ".".join(map(str, host_xila_version())),
    "data_alignment": alignment, "float_abi": float_abi,
}))


def compile_object(name, source):
    output = work / (name + ".o")
    subprocess.run(["clang", *flags, "-ffreestanding", "-fPIC", "-Os", "-I", root / "include", "-x", "c",
                    "-c", "-", "-o", output], input=source, text=True, check=True)
    return output


base = compile_object("base", "int value(void) { return 40; }")
link(work, work / "libbase.so.1", [base], ["value"])
# The first function is a tail call to an import.
middle = compile_object("middle", """
extern int value(void);
int forward(void) { return value(); }
int answer(void) { return forward() + 1; }
""")
link(work, work / "libmore.so.1", [middle, work / "libbase.so.1.link"], ["answer", "forward"])
# A second provider of the same function makes the import ambiguous.
twin = compile_object("twin", "int answer(void) { return 0; }")
link(work, work / "libtwin.so.1", [twin], ["answer"])
program = compile_object("program", """
#include <xila/application.h>
__attribute__((section(".note.xila.abi"), aligned(4), used))
static const struct { uint32_t names, size, type; char name[8]; uint32_t version; }
note = {5, 4, 1, "XILA", (XILA_VERSION_MAJOR << 16) | XILA_VERSION_MINOR};
extern int answer(void);
static volatile int calls;
int _xila_start(const XilaStartup *startup) { return answer() + ++calls; }
""")
for name, libraries in (("program", ["libmore"]), ("ambiguous", ["libmore", "libtwin"])):
    subprocess.run(["ld.lld", "-pie", "--no-dynamic-linker", "-Bsymbolic", "-z", "max-page-size=16",
                    f"--defsym=XILA_DATA_ALIGN={alignment}",
                    "-T", root / "sdk/rust/xila-sys/xila-static-pie.ld", program,
                    *(work / (library + ".so.1.link") for library in libraries),
                    "-o", work / name], check=True)
