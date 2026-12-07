"""The POSIX layer's range check agrees with exact integer arithmetic for every width.

`struct stat` members have different widths on the supported targets (32-bit and 64-bit
`off_t`, `ino_t`, `nlink_t`, `time_t`, `uid_t` and `gid_t`). The check takes the width
and the signedness as values, so this test compiles it once and runs it for each
combination of 1, 2, 4 and 8 bytes, signed and unsigned, at the limits of each range.
"""

import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HEADER = Path(__file__).resolve().parents[2] / "libraries/abi/application/sdk/posix"
PROGRAM = r"""
#include <stdio.h>
#include <stdlib.h>
#include "representable.h"

/* Each line of input: kind (u or s), value, size, is_signed. The output is 0 or 1. */
int main(void) {
    char kind;
    long long text_value;
    unsigned long long unsigned_value;
    unsigned size;
    int is_signed;
    while (scanf(" %c", &kind) == 1) {
        int result;
        if (kind == 'u') {
            if (scanf("%llu %u %d", &unsigned_value, &size, &is_signed) != 3)
                return 2;
            result = xila_fits_unsigned(unsigned_value, size, is_signed);
        } else {
            if (scanf("%lld %u %d", &text_value, &size, &is_signed) != 3)
                return 2;
            result = xila_fits_signed(text_value, size, is_signed);
        }
        printf("%d\n", result);
    }
    return 0;
}
"""


def limits(size, signed):
    bits = size * 8
    return (-(1 << (bits - 1)), (1 << (bits - 1)) - 1) if signed else (0, (1 << bits) - 1)


def cases():
    for size in (1, 2, 4, 8):
        for signed in (False, True):
            low, high = limits(size, signed)
            for value in {0, 1, high - 1, high, high + 1, high + 2, low - 1, low, low + 1, -1}:
                if 0 <= value < 1 << 64:
                    yield "u", value, size, signed, low <= value <= high
                if -(1 << 63) <= value < 1 << 63:
                    yield "s", value, size, signed, low <= value <= high
    yield "s", -(1 << 63), 8, True, True
    yield "s", -(1 << 63), 8, False, False
    yield "u", (1 << 64) - 1, 8, False, True
    yield "u", (1 << 64) - 1, 8, True, False


@unittest.skipUnless(shutil.which("cc") or shutil.which("clang"), "needs a C compiler")
class Representable(unittest.TestCase):
    def test_every_width_and_signedness(self):
        compiler = shutil.which("cc") or shutil.which("clang")
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "check.c"
            binary = Path(directory) / "check"
            source.write_text(PROGRAM)
            subprocess.run([compiler, "-Wall", "-Werror", "-I", str(HEADER), "-o", binary, source],
                           check=True)
            selected = list(cases())
            lines = "\n".join(f"{kind} {value} {size} {int(signed)}"
                              for kind, value, size, signed, _ in selected)
            output = subprocess.run([binary], input=lines, text=True, check=True,
                                    capture_output=True).stdout.split()
        self.assertEqual(len(output), len(selected))
        for answer, (kind, value, size, signed, expected) in zip(output, selected):
            with self.subTest(kind=kind, value=value, size=size, signed=signed):
                self.assertEqual(answer, str(int(expected)))


if __name__ == "__main__":
    unittest.main()
