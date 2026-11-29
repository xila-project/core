# 0043. Allow shared writes with sticky directory protection

- Status: Accepted
- Date: 2026-11-17
- Source: Recorded ([Pull request 635](https://github.com/xila-project/core/pull/635))
- Crates: `users`, `virtual_file_system`
- Review trigger: A shared directory needs a permission rule that the sticky bit cannot enforce.

## Context

An ordinary user needs access to temporary storage and shared data. A world-writable directory also lets users attempt to remove each other's files.

## Decision

Allow shared writes where needed and use the sticky bit to restrict remove and rename. Keep ownership checks in the VFS.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A private directory for every caller would prevent shared workflows. Unrestricted writes and removal would expose other users' entries.

## Consequences

Directory write access alone does not permit removing or renaming another user's entry in a sticky directory.

## References

- [`subsystems/virtual_file_system/src/file_system/namespace.rs`](../../subsystems/virtual_file_system/src/file_system/namespace.rs)
