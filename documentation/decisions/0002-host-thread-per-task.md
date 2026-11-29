# 0002. Map early Rust tasks to host threads

- Status: Superseded by 0012
- Date: 2023-12-27
- Source: Inferred
- Crates: `task`
- Review trigger: A supported platform cannot supply a host thread for each task.

## Context

No recorded decision was found. This record is inferred from the code and the history; it states the probable reasons, not a recorded decision.

The Rust task manager needed to run independent work on a host. The host already provided thread scheduling and join operations.

## Decision

Use one host thread for each task. Keep task metadata and parent relationships in the Core manager. Delegate scheduling to the host.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A scheduler inside Core would duplicate services the host already provided.

## Consequences

Each task needs its own stack. The later embedded runtime replaced host threads with cooperative futures.

## References

- [Commit `c23a8a64`](https://github.com/xila-project/core/commit/c23a8a64224adbcee3db2522b9d86ba7ce2dbab2)
- [Commit `0b15e8ed`](https://github.com/xila-project/core/commit/0b15e8edf9fac9c6734d6d694e0785530864756d)
- [Pull request 76](https://github.com/xila-project/core/pull/76)
