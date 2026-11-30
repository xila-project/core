# 0319. Measure test allocations per thread

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Core #677](https://github.com/xila-project/core/pull/677))
- Crates: `xila-testing-support`
- Review trigger: An allocation test must include work that the operation delegates to another thread.

## Context

A process-wide allocation counter also measures other test threads. This makes a test of allocation-free behavior fail when another thread allocates.

## Decision

Use thread-local allocation counters for operations executed by the test thread. Retain the process-wide counter for whole-process measurements.

## Impact on the design priorities

Target RAM, flash memory and processor time were not measured. On
x86_64-unknown-linux-gnu with default parallel test threads, the window event
queue test failed 20 of 500 runs before the change (revision `db3fd5af`, for
example left 9,804 right 9,795) and 0 of 500 after (revision `285690a0`); the
graphics heap test failed 0 of 300 both before and after (Core #677, merged
2026-11-19). The measurement now isolates test threads.

## Alternatives that were rejected

Assert on process-wide allocation deltas in parallel tests. Other threads can change the result.

## Consequences

A thread-local delta measures activity on the current thread. Use broader instrumentation when the operation sends work to other threads.

## References

- [Thread-local counters](https://github.com/xila-project/core/pull/677)
- [Flaky allocation tests](https://github.com/xila-project/core/issues/675)
- [Test allocation counters](../../libraries/testing/support/src/memory_manager.rs)
