# 0012. Run Core tasks on a cooperative async executor

- Status: Accepted
- Date: 2025-06-26
- Source: Recorded ([Pull request 76](https://github.com/xila-project/core/pull/76))
- Crates: `task`
- Review trigger: A measured workload requires a guarantee against executor starvation.

## Context

Portable microcontrollers need task concurrency without host threads or a stack for every routine that waits.

## Decision

Supersedes 0002.

Run Core tasks as futures on the Embassy executor. Let tasks yield while waiting for work. Let the platform supply the time driver.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A host thread per task depends on facilities unavailable to bare-metal targets. A private executor would repeat existing scheduling and wakeup code.

## Consequences

A task that does not yield can stall its executor. The task manager supplies identity and lifecycle information separately from the executor.

## References

- [Issue 69](https://github.com/xila-project/core/issues/69)
- [Issue 484](https://github.com/xila-project/core/issues/484)
- [`subsystems/task/README.md`](../../subsystems/task/README.md)
- [0002. Map early Rust tasks to host threads](0002-host-thread-per-task.md)
