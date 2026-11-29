# 0079. Select shutdown mounts without a sort buffer

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Pull request 924](https://github.com/xila-project/core/pull/924))
- Crates: `virtual_file_system`, `lifecycle`
- Review trigger: The measured mount count makes selection dominate shutdown time.

## Context

Storage shutdown needs to release nested mounts before their parents. Sorting a temporary index vector added code and used temporary storage.

## Decision

Select the deepest remaining mount at each step. Keep mount registration order among paths with equal length.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: The shutdown selection step reduced the measured Nano 33 BLE image by 6,832 bytes (per-step splits are approximate because link-time optimization merges functions; the total pull request delta of -25,520 bytes is exact; same setup as [0069](0069-compact-file-system-registries.md), [pull request 924](https://github.com/xila-project/core/pull/924), 2026-11-28).
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Sorting an index vector would need temporary memory and link sorting code for an infrequent operation.

## Consequences

The selection loop can scan the mount list more than once. The order and the first-error behavior stay the same.

## References

- [Issue 922](https://github.com/xila-project/core/issues/922)
- [`subsystems/lifecycle/README.md`](../../subsystems/lifecycle/README.md)
- [`subsystems/virtual_file_system/src/file_system/mounts.rs`](../../subsystems/virtual_file_system/src/file_system/mounts.rs)
