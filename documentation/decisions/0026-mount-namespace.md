# 0026. Protect mount points from namespace changes

- Status: Accepted
- Date: 2026-10-25
- Source: Recorded ([Pull request 523](https://github.com/xila-project/core/pull/523))
- Crates: `file_system`, `virtual_file_system`
- Review trigger: The VFS needs to move an active mount.

## Context

Removing or renaming a mounted subtree can make an active mount unreachable. Removing the mount directory at unmount can also delete an existing entry.

## Decision

Reject namespace mutations that invalidate an active mount. Keep the mount directory when unmounting. Create or remove entries separately from mount registration.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Deleting source directories on unmount mixes storage changes with a runtime namespace change. Namespace comparison uses path components, not string prefixes, so a mount at `/data` is not invalidated by a rename of `/data2` ([pull request 523](https://github.com/xila-project/core/pull/523), 2026-10-25).

## Consequences

A mount can cover an existing directory without taking ownership of that directory.

## References

- [Issue 521](https://github.com/xila-project/core/issues/521)
- [`subsystems/virtual_file_system/src/file_system/mounts.rs`](../../subsystems/virtual_file_system/src/file_system/mounts.rs)
