# 0054. Use a monotonic microsecond clock for browser timers

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded ([Pull request 817](https://github.com/xila-project/core/pull/817))
- Crates: `task`, `time`
- Review trigger: A browser timing test reports an early wake or a sustained increase in delay.

## Context

Millisecond rounding could schedule a browser timeout of zero. Chromium then applied its nested timeout clamp.

## Decision

Use `performance.now()` when available and retain a monotonic fallback. Round the timeout delay up. Keep the browser timer token in JavaScript.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: CPU time was not measured. In Chromium, the average delay after the change ranged from 10.4 to 10.6 milliseconds for a 10 millisecond sleep. It was about 13.5 milliseconds before.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Truncating the clock and delay to milliseconds can wake a task early or add delay through the browser clamp.

## Consequences

The browser still determines timer latency. Targets outside `wasm32-unknown-unknown` can use their existing time driver.

## References

- [Issue 764](https://github.com/xila-project/core/issues/764)
- [`subsystems/task/src/time_driver.rs`](../../subsystems/task/src/time_driver.rs)
