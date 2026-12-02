# 0050. Make task activity metrics optional and portable

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Pull request 666](https://github.com/xila-project/core/pull/666))
- Crates: `task`
- Review trigger: Per-poll overhead exceeds the budget of an instrumented target.

## Context

A monitoring application needs busy time per task and executor. Some supported targets lack 64-bit atomic operations.

## Decision

Time managed polls with a monotonic clock. Allocate task counters beside reusable storage slots. Use a sequence lock with 32-bit atomic loads and stores to read counters consistently. A reader-side high-water mark clamps reported values, so counters never decrease on a target without compare-and-swap.

Replace the owned `get_metrics` snapshot with `sample_metrics`. The callers
need counters and identifiers, so omit task names. Callers provide storage
and can detect truncation from the total counts. The sampler reads only the
task counters that fit. It stages references to executor counters in the
caller-provided slots and reads them after releasing the spawner lock. Keep
the lowest spawner registration marked for each executor so sampling can count
distinct executors in one pass. Return `Busy` when the task table is locked
for writing or a counter read reaches its retry limit.

## Impact on the design priorities

- RAM: on 32-bit targets the counters add 28 bytes per task slot plus 8 bytes per task future and task metadata, about 80 bytes per executor ([pull request 666](https://github.com/xila-project/core/pull/666), 2026-11-19).
- Flash memory: on `thumbv7em-none-eabihf` the `xila-task` crate measures 17,942 bytes of `.text` with the feature off (byte-identical to main) and 23,628 bytes plus 16 bytes of `.data` with the feature on; the poll path adds 334 bytes and the read path about 760 bytes. On the Arduino Nano 33 BLE the feature costs about 1.6 KiB of flash.
  For the sampling change in issue 1033, the release archive's `.text`
  grew from 21,400 to 25,456 bytes on the same target. Its `.data` and
  `.bss` stayed at 16 and 4 bytes. The archive excludes the code that callers
  instantiated from the previous asynchronous snapshot function. These
  measurements describe the archive before linking.
- CPU time: in a host micro-benchmark of 1,000,000 `yield_now` polls of one task, about 215 ns per poll with the feature off and 375 to 405 ns with it (measured before the review fixes, headless host, not hardware).
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Using a host-only profiler would omit bare-metal targets. A shared mutex on every clock read would add contention to the poll path.

## Consequences

The feature reports wall-clock time spent in polls. An executor can report idle time when the platform instruments its wait. Use `IdleGuard` from `begin_idle` when an idle interval spans callbacks.
Keep the guard on the executor thread and drop it before the next poll.
A guard dropped during unwind also ends the interval. Use `measure_idle`
when the wait fits in one closure. Sample from task or thread context.

## References

- [Issue 1033](https://github.com/xila-project/core/issues/1033)
- [`subsystems/task/README.md`](../../subsystems/task/README.md)
