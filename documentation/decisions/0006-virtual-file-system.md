# 0006. Separate file paths from file system implementations

- Status: Accepted
- Date: 2024-06-26
- Source: Inferred
- Crates: `file_system`, `virtual_file_system`
- Review trigger: A storage backend requires a second mount namespace.

## Context

No recorded decision was found. This record is inferred from the code and the history; it states the probable reasons, not a recorded decision.

The early file system had to serve paths across more than one storage implementation. A common namespace lets a caller open a file without choosing the storage implementation.

## Decision

Route file operations through a virtual file system (VFS). Keep the storage contract in `file_system` and the mount namespace in `virtual_file_system`.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A caller could choose a file system for each path. That would expose mount placement to every caller.

## Consequences

The VFS owns mount selection. A file system implements operations on the paths and objects within its mount.

## References

- [Commit `ecb556b3`](https://github.com/xila-project/core/commit/ecb556b34605cb7c94c1488bcd820317753f3157)
- [Pull request 39](https://github.com/xila-project/core/pull/39)
- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
