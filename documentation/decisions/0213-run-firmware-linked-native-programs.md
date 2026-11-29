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
  executable image allocation.
- Linked program code occupies firmware flash. The change has no single flash
  cost.
- Processor time is not measured.
- The launch controls each process's home, streams and optional network rights.
- Linked and loaded paths share process ownership.

## Alternatives that were rejected

Reject requiring the loader for firmware-linked entries. Reject a synchronous
fallback because it would block the executor.

## Consequences

Updating a linked program requires rebuilding the firmware. Rust linked programs
share the firmware allocator and panic handler. Discarded Rust call frames can
leak allocations from that allocator.

## References

- [Linked process implementation](https://github.com/xila-project/core/pull/890)
- [Linked entry contract](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/README.md#statically-linked-programs-native-linked)
- [Linked entry adapter](https://github.com/xila-project/core/blob/9192cac4/libraries/executable/src/linked.rs)
