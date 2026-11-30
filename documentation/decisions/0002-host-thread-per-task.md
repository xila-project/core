# 0002. Map early Rust tasks to host threads

- Status: Superseded by 0012
- Date: 2023-12-27
- Source: Recorded ([Commit `c23a8a64`](https://github.com/xila-project/core/commit/c23a8a64224adbcee3db2522b9d86ba7ce2dbab2), [Pull request 5](https://github.com/xila-project/core/pull/5), [Commit `0b15e8ed`](https://github.com/xila-project/core/commit/0b15e8edf9fac9c6734d6d694e0785530864756d))
- Crates: `task`
- Review trigger: A supported platform cannot supply a host thread for each task.

## Context

On 2023-12-27 the maintainer started the task module (commit `c23a8a64`, "Start to work on task"). It wrapped one host thread per task: `std::thread::Builder` with a name and an optional stack size, plus a join handle (`src/Task/Thread.rs`). On 2024-06-26 the manager was simplified to exactly one thread per task (commit `0b15e8ed`, "Rewind to one thread par task"). The Rust task manager needed to run independent work on a host. The host already provided thread scheduling and join operations.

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

Each task needs its own stack. The later embedded runtime replaced host threads with cooperative futures. [Issue 69](https://github.com/xila-project/core/issues/69) (2025-02-12) recorded the reason for that replacement: moving to `#![no_std]` with Embassy supports architectures without the Rust standard library (STM32, nRF), and only drivers rely on `std`. [Pull request 76](https://github.com/xila-project/core/pull/76) (2025-06-26) implemented the move; [0012](0012-cooperative-task-runtime.md) supersedes this record.

## References

- [Commit `c23a8a64`](https://github.com/xila-project/core/commit/c23a8a64224adbcee3db2522b9d86ba7ce2dbab2)
- [Pull request 5](https://github.com/xila-project/core/pull/5)
- [Commit `0b15e8ed`](https://github.com/xila-project/core/commit/0b15e8edf9fac9c6734d6d694e0785530864756d)
- [Issue 69](https://github.com/xila-project/core/issues/69)
- [Pull request 76](https://github.com/xila-project/core/pull/76)
