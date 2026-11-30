# 0213. Run firmware-linked entries through the native process runtime

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded ([Core #890](https://github.com/xila-project/core/pull/890))
- Crates: xila-abi-application, xila-executable, xila-native-loader, xila-sys
- Review trigger: A required linked program needs support on a target without stack switching.

## Context

A firmware can include applications even when the platform has no executable
memory allocation backend. Those entries still need the same process grants and
cleanup as loaded applications.

## Decision

Add `native-linked` and `linked_executable!` for trusted entries. Use the same
`ProcessOwner` and startup block as the loader. Resolve the current startup
block through the process group. Provide this adapter on targets with stack
switching.

## Impact on the design priorities

- A linked program needs a coroutine stack and process state, without a separate
  executable image allocation. Measured on the x86-64 test host, one suspended
  program held 7,847 bytes of live heap in 7 allocations (4,160-byte stack,
  2,768-byte boxed future, 728-byte process record, about 190-byte coroutine
  control block) (Core #890, 2026-11-26). The process record is 728 bytes on
  x86-64 and 456 bytes on Cortex-M4F (`-Zprint-type-sizes`, no graphics or
  network).
- Linked program code occupies firmware flash. Measured object sizes on
  Cortex-M4F before the final link: `xila-executable` with `native-linked`
  116,773 bytes, adapter symbols 12,690 bytes (the `run_linked` state machine
  alone 9,872 bytes), the whole `xila-abi-application` 179,638 bytes. Core has no
  firmware image, so the final firmware delta must be measured in Platforms
  (Core #890).
- Processor time is not measured.
- The launch controls each process's home, streams and optional network rights.
- Linked and loaded paths share process ownership.

## Alternatives that were rejected

Reject requiring the loader for firmware-linked entries: a linked entry needs
no ELF file and no executable memory (Core #890). Reject a synchronous fallback
on targets without stack switching, because it would block the executor
(Core #890).

## Consequences

Updating a linked program requires rebuilding the firmware. Rust linked programs
share the firmware allocator and panic handler. Discarded Rust call frames can
leak allocations from that allocator.

## References

- [Linked process implementation](https://github.com/xila-project/core/pull/890)
- [Linked entry contract](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/README.md#statically-linked-programs-native-linked)
- [Linked entry adapter](https://github.com/xila-project/core/blob/9192cac4/libraries/executable/src/linked.rs)
