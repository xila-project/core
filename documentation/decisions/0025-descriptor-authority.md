# 0025. Bind descriptor metadata changes to the opening task

- Status: Accepted
- Date: 2026-10-25
- Source: Recorded ([Pull request 527](https://github.com/xila-project/core/pull/527))
- Crates: `task`, `virtual_file_system`
- Review trigger: A supported caller must transfer descriptor authority between tasks.

## Context

A readable descriptor could change metadata without the required permissions. A numeric task identifier can also be reused.

## Decision

Keep the opening manager, task and registration generation with each descriptor and its duplicates. Check current credentials before metadata mutation. Serialize the check and mutation with namespace changes.

## Impact on the design priorities

- RAM: On x86-64, the synchronous file object grew from 80 to 104 bytes. The existing-file open still made 11 Rust allocation requests.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Caching an owner or storing only a numeric task identifier can authorize a stale descriptor.

## Consequences

The opening task's exit invalidates its authority. A synchronous operation returns `WouldBlock` on lock contention.

## References

- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
- [Pull request 523](https://github.com/xila-project/core/pull/523)
