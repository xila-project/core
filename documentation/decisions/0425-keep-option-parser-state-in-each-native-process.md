# 0425. Keep option parser state in each native process

- Status: Proposed
- Source: [Core #689](https://github.com/xila-project/core/issues/689)
- Date: 2026-12-25
- Crate: xila-abi-application
- Review trigger: A stored program needs writable application data.

## Context

The [stored loader](0401-run-native-images-from-the-code-store.md) rejects writable storage.
The C hexdump example used seven writable words in picolibc 1.8.12.
Resetting four public variables at launch left the private cursor shared.
A second launch could also reset the first process during a parse.

## Decision

Keep the loader checks. Use the three reentrant picolibc functions.
Compile the parser without its global variables or the functions that copy them.
The POSIX archive supplies the public functions and an accessor for the four lvalues.
A strong reference to any of them selects the archive member with the initial values.
Startup uses a weak reference to these values to select the process record layout.
The initial `optind` is 1, as POSIX requires. Picolibc starts with zero.
A program can thus read `optind` before the first call.

Allocate the parser record before the standard streams in the same heap allocation.
If this allocation fails, startup returns -1 before `main` and allocates nothing.
Each process has its own cursor. Threads of one process still share that cursor.
The program never releases the record. The host releases it one time with the process
heap, even after cancellation.

`<unistd.h>` and `<getopt.h>` define the four names as macros. Each macro calls its own
inline accessor, so a program that also declares `extern int optind;` compiles.
`<unistd.h>` does not add `struct option` or picolibc's parser type to a program.
Recompile applications that used the old variable symbols. A program must include one of
the two headers. It cannot give one of the four names to a structure member, a parameter
or a local variable.

## Alternatives

- A copy of the writable segment cannot redirect direct PC-relative loads in shared code.
- An Arm static base register needs a new calling convention and does not cover RISC-V.

## Impact on the design priorities

Sizes of the stored examples on 25 December 2026, with Clang 22 and `-Os`.
Flash is the stripped ELF file with the `stored.ld` linker script, linked at zero.
RAM is the writable data of the image plus the process record, without the streams.

| Target | Program | Flash before | Flash after | RAM before | RAM after |
|---|---|---:|---:|---:|---:|
| `thumbv7em-none-eabihf` | hexdump, with the parser | 20,260 B | 20,036 B | 28 + 72 B | 0 + 96 B |
| `thumbv7em-none-eabihf` | hello, without the parser | 16,664 B | 16,644 B | 0 + 72 B | 0 + 72 B |
| `riscv32imac-unknown-none-elf` | hexdump, with the parser | 22,748 B | 22,592 B | 28 + 72 B | 0 + 96 B |
| `riscv32imac-unknown-none-elf` | hello, without the parser | 19,100 B | 19,096 B | 0 + 72 B | 0 + 72 B |

The parser record takes 28 bytes. It fills 4 bytes of padding, so the process record
grows by 24 bytes. Each access to a public variable is now a function call.

## Consequences

- The stored loader and the [installer](0424-relocate-native-images-during-installation.md)
  accept hexdump. A loader test in the continuous integration links it
  for both targets, and fails if the program gets writable storage.
- A program with its own writable globals still cannot run from the store.
- `environ` and the other optional modules with global state do not change.
