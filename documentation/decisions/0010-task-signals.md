# 0010. Accumulate cooperative task signals

- Status: Accepted
- Date: 2025-02-10
- Source: Recorded ([Issue 58](https://github.com/xila-project/core/issues/58))
- Crates: `task`
- Review trigger: A signal consumer must observe every occurrence in order.

## Context

A task needs to receive events such as a termination request while it performs other work. [Issue 58](https://github.com/xila-project/core/issues/58) (2025-02-10) records the requirements: the signal is processed by the task itself, similar to Linux signals, and signals are not queued; they act like flags.

## Decision

Associate an accumulator of pending signals with each task. Let the task consume the signals and decide how to respond.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

An immediate cross-task callback would let the sender run code in another task's context.

## Consequences

Repeated occurrences of the same signal can coalesce. A termination signal does not stop a task that never observes it.

## References

- [Pull request 59](https://github.com/xila-project/core/pull/59)
- [`subsystems/task/src/signal.rs`](../../subsystems/task/src/signal.rs)
- [`subsystems/lifecycle/README.md`](../../subsystems/lifecycle/README.md)
