# 0066. Make cross-executor task placement explicit

- Status: Accepted
- Date: 2026-11-27
- Source: Recorded (maintainer decision of 2026-11-27; [Pull request 898](https://github.com/xila-project/core/pull/898))
- Crates: `task`
- Review trigger: A configured executor cannot meet its load or memory budget with fixed task affinity.

## Context

A firmware can have an executor per core. Moving a future that cannot cross threads would violate the assumptions of that future.

## Decision

Keep local spawning on the caller's executor. Provide a separate operation for explicit placement of a `Send` future. Let `spawn_send` build a local future on the chosen executor.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: on the default Arduino Nano 33 BLE image (458,752-byte slot), this change adds 672 bytes of flash, the first measured overflow of the slot ([issue 922](https://github.com/xila-project/core/issues/922), 2026-11-28).
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A general scheduler that moves all futures would require every local operation to implement `Send` or introduce unsafe transfers.

## Consequences

A task stays with its selected executor. Platforms can provide static slots for scheduler and timer queue storage.

## References

- [Pull request 616](https://github.com/xila-project/core/pull/616)
- [Issue 856](https://github.com/xila-project/core/issues/856)
- [Issue 922](https://github.com/xila-project/core/issues/922)
- [`subsystems/task/README.md`](../../subsystems/task/README.md)
