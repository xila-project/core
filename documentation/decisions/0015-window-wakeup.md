# 0015. Wake window consumers when events arrive

- Status: Accepted
- Date: 2026-05-13
- Source: Recorded ([Pull request 227](https://github.com/xila-project/core/pull/227))
- Crates: `graphics`, `task`
- Review trigger: A measured input event is delayed or causes a wakeup without work.

## Context

A window consumer that sleeps between polls adds delay before it handles input. A fixed sleep also wakes the task when no input arrives.

## Decision

Use a task waker to notify the consumer when the window has work. Let an idle consumer await an event.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A periodic sleep is easy to schedule but trades input latency for more frequent polling.

## Consequences

Window producers must publish the event before they wake the consumer.

## References

- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
- [`subsystems/graphics/src/window.rs`](../../subsystems/graphics/src/window.rs)
