# 0014. Use smoltcp for the network subsystem

- Status: Accepted
- Date: 2026-01-25
- Source: Recorded ([Pull request 154](https://github.com/xila-project/core/pull/154))
- Crates: `network`
- Review trigger: A required protocol cannot fit the target's memory budget with smoltcp.

## Context

Core needs one embedded network stack that can also run against host and simulated interfaces. [Pull request 154](https://github.com/xila-project/core/pull/154) (2026-01-25) replaced the previous `embassy-net` dependency with `smoltcp`; [issue 105](https://github.com/xila-project/core/issues/105) records the resolution in 2026-10: the network subsystem provides working smoltcp-based TCP, UDP and DNS paths.

## Decision

Use smoltcp for network protocol handling. Adapt interfaces and asynchronous socket operations in the Core network subsystem.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

The previous `embassy-net` integration had a separate network stack adapter. Use smoltcp interfaces directly for the new integration.

## Consequences

Core owns the runtime network manager. Device and socket code use the same protocol implementation across backends.

## References

- [Issue 105](https://github.com/xila-project/core/issues/105)
- [Issue 136](https://github.com/xila-project/core/issues/136)
- [`subsystems/network/src/lib.rs`](../../subsystems/network/src/lib.rs)
- [`subsystems/network/src/manager/stack.rs`](../../subsystems/network/src/manager/stack.rs)
