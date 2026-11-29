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

Target RAM, flash memory and processor time were not measured. The event queue test went from 20 failures in 500 runs to zero in 500 runs on the measured host. The measurement now isolates test threads.

## Alternatives that were rejected

Assert on process-wide allocation deltas in parallel tests. Other threads can change the result.

## Consequences

A thread-local delta measures activity on the current thread. Use broader instrumentation when the operation sends work to other threads.

## References

- [Test allocation counters](../../libraries/testing/support/src/memory_manager.rs)
