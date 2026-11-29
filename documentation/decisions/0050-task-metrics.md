# 0050. Make task activity metrics optional and portable

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Pull request 666](https://github.com/xila-project/core/pull/666))
- Crates: `task`
- Review trigger: Per-poll overhead exceeds the budget of an instrumented target.

## Context

A monitoring application needs busy time per task and executor. Some supported targets lack 64-bit atomic operations.

## Decision

Time managed polls with a monotonic clock. Allocate task counters beside reusable storage slots. Use a sequence lock with 32-bit atomic loads and stores to read counters consistently.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Using a host-only profiler would omit bare-metal targets. A shared mutex on every clock read would add contention to the poll path.

## Consequences

The feature reports wall-clock time spent in polls. An executor can report idle time when the platform instruments its wait. Keep readers out of preempting interrupt contexts.

## References

- [`subsystems/task/README.md`](../../subsystems/task/README.md)
