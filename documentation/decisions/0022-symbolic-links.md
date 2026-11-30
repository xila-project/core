# 0022. Resolve symbolic links in the VFS namespace

- Status: Accepted
- Date: 2026-10-20
- Source: Recorded ([Issue 476](https://github.com/xila-project/core/issues/476))
- Crates: `file_system`, `virtual_file_system`
- Review trigger: A backend needs a link operation that crosses the mount boundary.

## Context

A symbolic link stores a path to another entry. Applications need the same link behavior when that path crosses a mount.

## Decision

Resolve symbolic links in the VFS. Keep the choice to follow the final link explicit. The resolver follows at most 40 symbolic links in one path resolution (the `MAX_SYMLINKS` bound recorded in [pull request 815](https://github.com/xila-project/core/pull/815), 2026-11-22).

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Leaving all traversal to each backend would prevent links across mounts and give callers inconsistent behavior.

## Consequences

A caller can operate on the link itself. Directory capabilities require an additional rule to restrict traversal: a WASI preopen root is resolved once, and later revalidation does not follow links, so a replaced link returns a path-escape error ([pull request 815](https://github.com/xila-project/core/pull/815)).

## References

- [Pull request 479](https://github.com/xila-project/core/pull/479)
- [Pull request 815](https://github.com/xila-project/core/pull/815)
- [`subsystems/virtual_file_system/src/file_system/links.rs`](../../subsystems/virtual_file_system/src/file_system/links.rs)
