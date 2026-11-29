# 0051. Yield to browser tasks when a managed task yields

- Status: Accepted
- Date: 2026-11-20
- Source: Recorded ([Pull request 765](https://github.com/xila-project/core/pull/765))
- Crates: `task`
- Review trigger: Browser measurements show that a self-waking task still delays rendering or input.

## Context

A managed task that wakes itself through a promise can keep the browser processing microtasks. Rendering and input then wait. On `wasm32`, the previous `yield_now` was a 10 ms timer sleep; with the 1 ms-floored clock and the clamped `setTimeout(0)` re-arm, each out-of-fuel quantum cost about 14 ms ([pull request 765](https://github.com/xila-project/core/pull/765), 2026-11-20).

## Decision

Post work through `MessageChannel` where the browser provides it. Share one channel and wake waiting tasks when the message runs.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: in headless Chromium 156, inside a managed task, 1,000 consecutive yields take 22 ms with this change; the previous 10 ms timer yield took 13.8 ms per yield (200 yields took 2,756 ms) ([pull request 765](https://github.com/xila-project/core/pull/765), 2026-11-20).
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

An immediate promise wake can starve rendering and input. A fixed timer adds a minimum delay to every yield.

## Consequences

The scheduler gives the browser a chance to process rendering and input. Restricted contexts need a fallback when `MessageChannel` is unavailable. The older task README still describes the fixed delay.

## References

- [Pull request 817](https://github.com/xila-project/core/pull/817)
- [`subsystems/task/src/macrotask.rs`](../../subsystems/task/src/macrotask.rs)
