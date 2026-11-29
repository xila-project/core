# 0004. Associate running tasks with user and group identities

- Status: Accepted
- Date: 2024-06-16
- Source: Inferred
- Crates: `task`, `users`, `virtual_file_system`
- Review trigger: A service needs an identity that a user and group cannot represent.

## Context

No recorded decision was found. This record is inferred from the code and the history; it states the probable reasons, not a recorded decision.

File operations need a user identity to enforce permissions consistently across entry points.

## Decision

Keep the user and group identities in the task manager. Keep account names and group membership in the users manager. Reserve root for the built-in system identity.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A caller could attach a user name to every operation. This would duplicate name resolution and make it easier to use the wrong identity.

## Consequences

The VFS can authorize work on behalf of a task. The account store can persist identities independently of task lifetimes.

## References

- [Commit `51d76d7f`](https://github.com/xila-project/core/commit/51d76d7ff822679924a2a2ec1771c0735b554fa8)
- [Commit `b56bd456`](https://github.com/xila-project/core/commit/b56bd45660c5d92e7750ca0ab6ce124986196c4c)
- [Pull request 54](https://github.com/xila-project/core/pull/54)
- [`subsystems/users/src/manager.rs`](../../subsystems/users/src/manager.rs)
- [`subsystems/task/src/manager/metadata.rs`](../../subsystems/task/src/manager/metadata.rs)
