# 0055. Track open device references by mount identity

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded ([Pull request 824](https://github.com/xila-project/core/pull/824))
- Crates: `virtual_file_system`
- Review trigger: Device references can move between mounts without reopening.

## Context

Two mounts can wrap the same device or share an address for zero-sized values. Comparing the device address can charge a reference to a different mount: every `Box` of a zero-sized type has the same dangling address, so close and duplicate could find the wrong entry while open found the right one ([issue 796](https://github.com/xila-project/core/issues/796), 2026-11-22).

## Decision

Record the mount that owns an open reference. Release the reference against that mount.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Pointer equality does not establish that two entries represent the same mount.

## Consequences

The VFS can give each mount the correct busy state during unmount.

## References

- [Issue 796](https://github.com/xila-project/core/issues/796)
- [`subsystems/virtual_file_system/src/file_system/mounts.rs`](../../subsystems/virtual_file_system/src/file_system/mounts.rs)
