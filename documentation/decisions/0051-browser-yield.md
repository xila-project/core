# 0051. Yield to browser tasks when a managed task yields

- Status: Accepted
- Date: 2026-11-20
- Source: Recorded ([Pull request 765](https://github.com/xila-project/core/pull/765))
- Crates: `task`
- Review trigger: Browser measurements show that a self-waking task still delays rendering or input.

## Context

A managed task that wakes itself through a promise can keep the browser processing microtasks. Rendering and input then wait. A fixed ten-millisecond delay adds latency.

## Decision

Post work through `MessageChannel` where the browser provides it. Share one channel and wake waiting tasks when the message runs.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

An immediate promise wake can starve rendering and input. A fixed timer adds a minimum delay to every yield.

## Consequences

The scheduler gives the browser a chance to process rendering and input. Restricted contexts need a fallback when `MessageChannel` is unavailable. The older task README still describes the fixed delay.

## References

- [Pull request 817](https://github.com/xila-project/core/pull/817)
- [`subsystems/task/src/macrotask.rs`](../../subsystems/task/src/macrotask.rs)
