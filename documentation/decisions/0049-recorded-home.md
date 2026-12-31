# 0049. Store each account's home independently of its name

- Status: Accepted. [0456](0456-save-persistent-data-completely-or-not-at-all.md) supersedes the numeric home of older records.
- Date: 2026-11-19
- Source: Recorded (maintainer decision of 2026-11-18; [Pull request 670](https://github.com/xila-project/core/pull/670))
- Crates: `users`, `virtual_file_system`
- Review trigger: A supported account operation needs to move an existing home.

## Context

Renaming a user must preserve access to the same files. Existing accounts already have homes named by numeric identifier. The maintainer confirmed on 2026-11-18 that new accounts start at `/users/<user name>` and that renaming a user keeps the recorded home.

## Decision

Store the home path in the account record. Start new accounts at `/users/<user name>`. Resolve older records to their numeric home without writing storage at boot.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Recomputing the home from the current name would change its location on rename. Migrating every older record at boot would cause unnecessary writes.

## Consequences

A rename preserves the recorded path. Moving a home requires a separate operation.

## References

- [`subsystems/users/src/home.rs`](../../subsystems/users/src/home.rs)
- [`libraries/authentication/src/lib.rs`](../../libraries/authentication/src/lib.rs)
