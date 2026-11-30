# 0081. Keep synchronous VFS backend operations out of async state machines

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Pull request 924](https://github.com/xila-project/core/pull/924))
- Crates: `virtual_file_system`, `file_system`
- Review trigger: A backend probe needs to suspend to complete safely.

## Context

Some VFS helpers polled a synchronous backend call exactly once. Their async wrappers duplicated state machines at caller sites.

## Decision

Use plain functions for synchronous backend probes. Keep async entry points where the VFS must wait.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: The direct backend call step reduced the measured Nano 33 BLE image by 10,704 bytes (447,144 to 436,440 bytes in the step table of [pull request 924](https://github.com/xila-project/core/pull/924), 2026-11-28; per-step splits are approximate because link-time optimization merges functions; setup as in [0069](0069-compact-file-system-registries.md)).
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Wrapping an immediate result in an async block can add flash without introducing a suspension.

## Consequences

The public asynchronous operations still await applicable locks and pending device input or output. These backend probes add no suspension. `virtual_file_system::poll` was removed entirely because no Xila repository used it ([pull request 924](https://github.com/xila-project/core/pull/924)).

## References

- [Issue 922](https://github.com/xila-project/core/issues/922)
- [`subsystems/virtual_file_system/src/file_system/attributes.rs`](../../subsystems/virtual_file_system/src/file_system/attributes.rs)
- [0019. Use one polling contract for device input and output](0019-polling-input-output.md)
