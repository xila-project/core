# 0460. Check the right in the operation

- Status: Accepted
- Date: 2026-12-26
- Source: Recorded with the change
- Crates: `xila-task`, `xila-users`, `xila-authentication`, `xila-crash`, `xila-local-time`, `xila-network`, `xila-time`, `xila-virtual-file-system`
- Review trigger: An operation needs a right that is not root, the group `sudo` or the access to a node, or a root task must give one of its rights to another task.

## Context

Seven places in Core had each their own check that the task runs as root. Most returned
`PermissionDenied`, and some an error of their own. No text said where a new operation must do its check.

## Decision

The check belongs in the operation, not in its callers. Its form depends on where the state is.

| Where the state is | The check |
| --- | --- |
| Behind a device node | The mode and the group of the node, set in the same step as the mount. Each command that changes state has the direction `Write`. The descriptor then carries the right (decision [0025](0025-descriptor-authority.md)) |
| In a file | The virtual file system, with the task of the caller |
| In memory or in raw flash | The operation calls `task_manager.require_root(task)?`, before it reads or changes a state |
| In a table that can change during the operation | The check and the change are under the same lock |

More rules:

- An operation without a task parameter is a trusted interface of the kernel. Its documentation must say so. Native programs are trusted (decision [0048](0048-native-trust.md)).
- A caller can ask for the right only to select what it shows. This answer never replaces the check. `users::Manager::is_administrator` gives the answer for root and the group `sudo`.
- If a caller waits for a person after its own check, the operation checks again.

`task::Manager::require_root` returns `task::Error::OperationNotPermitted`, which becomes `EPERM`.
A program can then see the difference between "only root can do this" and "the mode of this file
refuses you", which stays `PermissionDenied` (`EACCES`). `xila-authentication` and `xila-time` keep
their own errors with a more precise text. They use the same check.

## Impact on the design priorities

- RAM: no static RAM.
- Flash memory: see the size probe of the pull request.
- Security and stability: one check to review in place of seven.

## Alternatives that were rejected

- A task parameter for each device command. Each driver then needs its own check, and each device gets more code.
- A type that proves the right. It stays valid after the user of the task changes, and each interface changes.
- Checks in the callers, with a lint. The lint cannot know which state is protected.
- `PermissionDenied` for the common check. A program cannot see the difference from a refused file.

## Consequences

A caller that compares the error of `local_time::set`, `Manager::save_configuration`,
`format_block_device` or `crash::persistence::clear` must use `OperationNotPermitted`. The two resets of
`xila-authentication` give the task error `OperationNotPermitted` in `Error::Task`.
