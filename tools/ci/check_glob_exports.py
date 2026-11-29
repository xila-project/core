"""Report public glob re-exports that are absent from the allow list."""

from collections import Counter
from pathlib import Path
import os
import re
import subprocess
import sys


GENERATED_DIRECTORY = "libraries/time_zone/src/generated/"
GENERATED_FILES = {
    "libraries/abi/application/sdk/rust/xila-sys/src/bindings.rs",
    "libraries/abi/application/sdk/rust/xila-sys/src/graphics/generated.rs",
}
NON_CODE = re.compile(
    r'//[^\n]*|(?P<block>/\*)|'
    r'r(?P<hashes>#{0,255})".*?"(?P=hashes)|"(?:\\.|[^"\\])*"|'
    r"'(?:\\.|[^'\\\n])'",
    re.DOTALL,
)
BLOCK_DELIMITER = re.compile(r"/\*|\*/")
MACRO_DEFINITION = re.compile(
    r"(?<!#)\b(?:(?P<legacy>macro_rules)\s*!\s*|macro\s+)"
    r"(?:r#)?[^\W\d]\w*\s*(?P<opening>[({\[])"
)
DELIMITER = re.compile(r"[(){}\[\]]")
PUBLIC_USE = re.compile(r"\bpub\s+use\b\s*([^;]+);")
GLOB = re.compile(r"(?:\s*:\s*:|[{,])\s*\*")


def token_tree_end(code, start):
    """Return the position after a delimited Rust token tree."""
    depth = 0
    for delimiter in DELIMITER.finditer(code, start):
        depth += 1 if delimiter[0] in "({[" else -1
        if depth == 0:
            return delimiter.end()
    return len(code)


def without_macro_definitions(code):
    """Mask macro definitions while preserving source line numbers."""
    parts = []
    end = 0
    while match := MACRO_DEFINITION.search(code, end):
        parts.append(code[end:match.start()])
        end = token_tree_end(code, match.start("opening"))
        if not match["legacy"] and match["opening"] == "(":
            # A `macro` definition with a separate matcher has a second group.
            body = re.match(r"\s*\{", code[end:])
            if body:
                end = token_tree_end(code, end + body.end() - 1)
        parts.append("~" + "\n" * code.count("\n", match.start(), end))
    parts.append(code[end:])
    return "".join(parts)


def glob_exports(source):
    """Yield each glob re-export and its line number."""
    parts = []
    end = 0
    while match := NON_CODE.search(source, end):
        parts.append(source[end:match.start()])
        end = match.end()
        if match["block"]:
            depth = 1
            for delimiter in BLOCK_DELIMITER.finditer(source, end):
                depth += 1 if delimiter[0] == "/*" else -1
                if depth == 0:
                    end = delimiter.end()
                    break
            else:
                end = len(source)
        prefix = "" if match[0].startswith("/") else "~"
        parts.append(prefix + "\n" * source.count("\n", match.start(), end) + " ")
    parts.append(source[end:])
    code = without_macro_definitions("".join(parts))

    for match in PUBLIC_USE.finditer(code):
        if GLOB.search(match[1]):
            yield code.count("\n", 0, match.start()) + 1, re.sub(r"\s+", "", match[1])


def main():
    root = Path(subprocess.check_output(
        ["git", "rev-parse", "--show-toplevel"], text=True
    ).rstrip("\n"))
    allowed = Counter(
        line for line in Path(__file__).with_suffix(".allow").read_text().splitlines()
        if line and not line.startswith("#")
    )
    tracked = subprocess.check_output(
        ["git", "ls-files", "--deduplicate", "-z", "--", "*.rs"], cwd=root
    )
    failed = False
    for path in os.fsdecode(tracked).split("\0"):
        if not path or path.startswith(GENERATED_DIRECTORY) or path in GENERATED_FILES:
            continue
        try:
            source = (root / path).read_text(encoding="utf-8")
        except FileNotFoundError:
            continue
        except UnicodeDecodeError as error:
            print(f"{path}: invalid UTF-8 at byte {error.start}", file=sys.stderr)
            failed = True
            continue
        for line, export in glob_exports(source):
            entry = f"{path} {export}"
            if allowed[entry]:
                allowed[entry] -= 1
                continue
            print(f"{path}:{line}: public glob re-export: pub use {export};")
            failed = True
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
