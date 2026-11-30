# 0029. Separate monotonic time from adjustable UTC

- Status: Accepted
- Date: 2026-10-26
- Source: Recorded ([Pull request 533](https://github.com/xila-project/core/pull/533))
- Crates: `time`, `task`
- Review trigger: A supported time source cannot provide a monotonic clock.

## Context

A clock correction can change the measured length of an operation if the operation uses civil time. [Issue 464](https://github.com/xila-project/core/issues/464) (2026-10-19) records the defect: uptime, the LVGL tick, network timeouts, UI refresh cadence and WASI deadlines all read the adjustable wall clock. UTC corrections must not affect deadlines, the LVGL tick or uptime.

## Decision

Use monotonic time for clocks that measure elapsed time or deadlines. Use Coordinated Universal Time (UTC) for calendar time and persistent timestamps.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A single adjustable clock can move an elapsed-time deadline forward or backward.

## Consequences

A timer and its deadline must use the same clock. The system can synchronize UTC without resetting elapsed timers.

## References

- [Issue 463](https://github.com/xila-project/core/issues/463)
- [Issue 464](https://github.com/xila-project/core/issues/464)
- [`subsystems/time/src/manager.rs`](../../subsystems/time/src/manager.rs)
