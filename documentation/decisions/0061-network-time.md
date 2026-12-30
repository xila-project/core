# 0061. Run network clock synchronization in the network subsystem

- Status: Accepted
- Date: 2026-11-25
- Source: Recorded ([Pull request 877](https://github.com/xila-project/core/pull/877))
- Crates: `network`, `time`
- Review trigger: A required network time source needs authentication or accuracy that the service cannot supply.

## Context

A network time service needs the runtime resolver, sockets, task spawner and clock manager.

## Decision

Use `sntpc` for Simple Network Time Protocol (SNTP). Keep scheduling, configuration and clock updates in the network subsystem.

Until the first synchronization, retry after 15 seconds, then double the delay up to 5 minutes, because TLS needs the network time. After it, retry after 60 seconds up to 30 minutes ([issue 1723](https://github.com/xila-project/core/issues/1723)).

## Impact on the design priorities

- RAM: `Configuration` occupies 32 bytes on a 32-bit target. Server names are stored separately on the heap ([pull request 877](https://github.com/xila-project/core/pull/877), 2026-11-25).
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Implementing the protocol again would duplicate parsing and validation. A separate runtime crate would still need the same manager dependencies.

## Consequences

The service adjusts UTC. Monotonic deadlines remain independent of network clock corrections. The default `pool.ntp.org` is a documented placeholder; a vendor pool zone must be requested before release ([issue 882](https://github.com/xila-project/core/issues/882)).

## References

- [Issue 874](https://github.com/xila-project/core/issues/874)
- [`subsystems/network/src/sntp.rs`](../../subsystems/network/src/sntp.rs)
- [0029. Separate monotonic time from adjustable UTC](0029-clock-domains.md)
