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
- Each linked program retains the library code it uses. Total flash use is not
  measured.
- Processor time is not measured.
- The archive rejects unexpected strong imports and lifecycle sections that
  could run at firmware startup.
- Programs can keep their standard C function names.

## Alternatives that were rejected

Reject sharing writable library state across linked programs. Reject overlapping
launches of the same C program because they would still share its static data.

## Consequences

Different C programs can run concurrently. A second launch of the same exclusive
program gets a busy status. Application statics and some picolibc state persist
across launches.

## References

- [Archive localization and exclusive launch](https://github.com/xila-project/core/pull/891)
- [Link archive contract](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/sdk/README.md#linked-c-programs-link-archive)
