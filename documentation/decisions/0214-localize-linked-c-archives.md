# 0214. Localize linked C archives and serialize each program

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded ([Core #891](https://github.com/xila-project/core/pull/891))
- Crates: xila-abi-application, xila-executable
- Review trigger: A linked C program needs concurrent instances or cannot reset its runtime state.

## Context

Two C programs can define the same standard library symbols. Two launches of one
linked program also share that program's writable static data.

## Decision

Use `link-archive` to combine each program and its runtime into one archive.
Keep only its entry as a public defined symbol. Use the exclusive form of
`linked_executable!` for C programs. Reset the supported SDK state before each
launch.

## Impact on the design priorities

- Each linked program has its own static state. Its amount depends on the
  program.
- Each linked program retains the library code it uses. The linked hexdump
  program measured 22,323 bytes of text and data on Xtensa ESP32-S3 (27,777
  without `--gc-sections`), 20,240 bytes on riscv32imac (26,312) and 19,864
  bytes on Cortex-M4F (24,964) in minimal final links (Applications #235,
  2026-11-28). The Core-side total flash of a localized archive is not
  measured.
- Processor time is not measured.
- The archive rejects unexpected strong imports and lifecycle sections that
  could run at firmware startup.
- Programs can keep their standard C function names.

## Alternatives that were rejected

Reject sharing writable library state across linked programs: two linked C
programs collide on the startup symbol, the POSIX descriptor table, the standard
stream objects, `environ`, the `atexit` table and picolibc statics, and per-process
state cannot isolate those without patching picolibc (Core #890 phase 2 notes).
Reject adding new objects to the previous archive instead of replacing it,
because an old entry could remain (Core #915). Reject overlapping launches of
the same C program because they would still share its static data; the exclusive
slot returns a busy status (Core #891). Reject running lifecycle sections of
linked archives at firmware startup (Core #917).

## Consequences

Different C programs can run concurrently. A second launch of the same exclusive
program gets a busy status. Application statics and some picolibc state persist
across launches.

## References

- [Archive localization and exclusive launch](https://github.com/xila-project/core/pull/891)
- [Linked program flash measurements](https://github.com/xila-project/applications/pull/235)
- [Link archive contract](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/sdk/README.md#linked-c-programs-link-archive)
