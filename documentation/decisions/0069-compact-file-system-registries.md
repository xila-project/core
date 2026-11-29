# 0069. Use sorted vectors for small file system registries

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Pull request 924](https://github.com/xila-project/core/pull/924))
- Crates: `virtual_file_system`
- Review trigger: A measured device or pipe workload makes vector updates too expensive.

## Context

Device and pipe registries have few entries on small devices. Each tree instantiation added its own node-management code to flash.

## Decision

Keep these registries in inode order in vectors. Find entries by binary search. Allocate the lowest free inode above zero.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: The sorted registry step reduced the measured Nano 33 BLE image by approximately 7,984 bytes.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Trees avoid shifting entries during insertion and removal. Their flash cost was higher for this workload.

## Consequences

Insertion and removal can move later entries. Lookup and iteration preserve the expected inode order.

## References

- [Issue 922](https://github.com/xila-project/core/issues/922)
- [`subsystems/virtual_file_system/src/file_system.rs`](../../subsystems/virtual_file_system/src/file_system.rs)
