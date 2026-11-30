# 0009. Keep task and user policy above file system backends

- Status: Accepted
- Date: 2024-11-28
- Source: Recorded ([Commit `0b3eb16e`](https://github.com/xila-project/core/commit/0b3eb16eac6234a2bf93e260b27e0cfdc5f16b41), [Pull request 47](https://github.com/xila-project/core/pull/47))
- Crates: `file_system`, `virtual_file_system`
- Review trigger: A backend must enforce permissions outside the Core runtime.

## Context

The VFS has the task and user context for access checks. Storage backends do not need those managers to read or write file attributes.

## Decision

Keep task and user dependencies out of the file system contract. Perform access checks in the VFS and pass file attributes to the backend.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Putting task and user lookup in each backend would duplicate authorization policy and couple storage to the runtime.

## Consequences

Direct backend access requires trusted code. Backends can also serve image or test tools without a task manager. [Pull request 931](https://github.com/xila-project/core/pull/931) (2026-11-28) removed the remaining crate-level dependency of `file_system` on `task`, so the boundary also holds at the dependency level.

## References

- [Pull request 47](https://github.com/xila-project/core/pull/47)
- [Pull request 931](https://github.com/xila-project/core/pull/931)
- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
- [`libraries/file_system/src/lib.rs`](../../libraries/file_system/src/lib.rs)
