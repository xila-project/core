# 0021. Separate executable payloads from mutable data

- Status: Accepted
- Date: 2026-10-20
- Source: Recorded ([Issue 255](https://github.com/xila-project/core/issues/255), [Pull request 477](https://github.com/xila-project/core/pull/477))
- Crates: `virtual_file_system`, `users`
- Review trigger: A new storage role cannot fit the existing mount and permission model.

## Context

An embedded multi-user system needs distinct locations for executable files, configuration, persistent data and device endpoints. [Issue 255](https://github.com/xila-project/core/issues/255) (2026-10-12) records the goal: a clear Xila contract with full directory names kept, not a conversion to Linux FHS conventions.

## Decision

Use `/system` for kernel-managed resources and `/devices` for devices. Keep application payloads, configuration and data in their own roots. Keep user-specific state in user homes.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Keeping executable payloads and writable application state together makes permissions and updates harder to apply independently.

## Consequences

Mounts and access policies can follow the role of each root. Account home paths and application access rules have separate decisions.

## References

- [Issue 255](https://github.com/xila-project/core/issues/255)
- [Pull request 561](https://github.com/xila-project/core/pull/561)
- [Pull request 670](https://github.com/xila-project/core/pull/670)
- [`subsystems/virtual_file_system/src/lib.rs`](../../subsystems/virtual_file_system/src/lib.rs)
