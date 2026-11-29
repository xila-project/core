# 0006. Separate file paths from file system implementations

- Status: Accepted
- Date: 2024-06-26
- Source: Recorded ([Commit `ecb556b3`](https://github.com/xila-project/core/commit/ecb556b34605cb7c94c1488bcd820317753f3157), [Pull request 3](https://github.com/xila-project/core/pull/3), [Pull request 15](https://github.com/xila-project/core/pull/15))
- Crates: `file_system`, `virtual_file_system`
- Review trigger: A storage backend requires a second mount namespace.

## Context

The first virtual file system branch started on 2023-12-25 with [pull request 3](https://github.com/xila-project/core/pull/3) ("Not complete, but working on linux"). On 2024-06-26 the maintainer added the virtual file system module and refactored the file type around it (commit `ecb556b3`, "Add virtual file system module and refactor file_type accordingly"), and [pull request 15](https://github.com/xila-project/core/pull/15) (2024-07-06) merged the feature. The early file system had to serve paths across more than one storage implementation. A common namespace lets a caller open a file without choosing the storage implementation.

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
- [Pull request 3](https://github.com/xila-project/core/pull/3)
- [Pull request 15](https://github.com/xila-project/core/pull/15)
- [Pull request 39](https://github.com/xila-project/core/pull/39)
- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
