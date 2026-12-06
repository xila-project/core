# 0346. Read file timestamps without 128-bit arithmetic

- Status: Accepted
- Date: 2026-12-06
- Source: Recorded ([Core #1086](https://github.com/xila-project/core/issues/1086))
- Crates: `time`, `virtual_file_system`, `network`
- Review trigger: A supported time source needs a range or a resolution that 64-bit seconds and 32-bit nanoseconds cannot represent, or a measurement on hardware shows that the interrupt mask time of a UTC read matters.

## Context

`time::Timestamp` is a signed 128-bit count of nanoseconds. The virtual file system stores whole seconds only. Before this change, each `VirtualFileSystem::get_time` call:

1. converted the ticks to a `Duration` with a 128-bit multiplication and division (`EmbassyClock::now`);
2. built a 128-bit nanosecond value and added a 128-bit correction, with the monotonic clock read inside the critical section;
3. divided the sum by one billion twice, for the seconds and for the remainder.

The supported microcontrollers are 32-bit and have no instruction for 64-bit or 128-bit division. [Decision 0029](0029-clock-domains.md) separates monotonic time from UTC. It does not decide the representation.

## Decision

- Keep the UTC correction as `i64` seconds and `u32` nanoseconds (`RealtimeStatus::correction_seconds` and `correction_nanoseconds`). The nanoseconds are always in `0..1_000_000_000`. A negative correction rounds its seconds toward the past.
- Add `Manager::realtime_seconds` and `Manager::realtime_parts`. They compute UTC with 64-bit and 32-bit arithmetic only. The file system calls `realtime_seconds`.
- Keep `Manager::realtime_now` and `Timestamp` as 128-bit nanoseconds for callers that need the full value. `realtime_now` builds its result with `Timestamp::from_parts`, which has no division.
- Add `Timestamp::try_as_parts`. It divides in 64-bit steps, so it links no 128-bit division. `try_as_seconds` uses it.
- Read the monotonic clock before the critical section in `realtime_parts` and `set_realtime`. The critical section copies or replaces the correction (12 bytes) and does no arithmetic.
- Convert ticks with 64-bit arithmetic. A tick rate that divides one second exactly needs a multiplication only.

## Impact on the design priorities

- RAM: not measured. The correction changes from one 16-byte integer to an 8-byte and a 4-byte field. The size of the manager was not compared.
- Flash memory: on `thumbv7em-none-eabihf`, profile `release-embedded`, default features, `.text` falls from 182,692 to 181,964 bytes (-728). `VirtualFileSystem::get_time` falls from 860 to 176 bytes. Compiler: rustc 1.100.0. C compiler: Debian Clang 19.1.7, not the pinned Clang, so the absolute values differ from `baseline.json` (182,492). The Core size probe of [decision 0344](0344-link-a-core-size-probe.md) measured both numbers on 2026-12-06 at Core `223edeeb` and with this change ([Core #1086](https://github.com/xila-project/core/issues/1086)).
- CPU time: a read does one 64-bit division by the tick rate for the seconds and the remainder (one routine call, `__aeabi_uldivmod`) and no 128-bit routine. Before, it did that division and the 128-bit conversion, plus two 128-bit divisions in the file system. The time of one call was not measured on hardware. The masked-interrupt time of a UTC read no longer includes the monotonic clock read or the calls through `&dyn MonotonicClock`.
- Security and stability: the range of the clock narrows from the full 128-bit range to `i64` seconds, about 2.9 x 10^11 years. A value outside it fails with `Error::Overflow` when it is set. A read that overflows `i64` seconds fails the same way. Host tests cover the boundaries.
- Maintainability: one more function pair in the `time` interface. `RealtimeStatus` gains the `parts_at` method, which the real-time clock write-back and the TLS clock use instead of their own arithmetic.

## Alternatives that were rejected

- Keep 128-bit nanoseconds: the file system pays for a range that it does not store.
- Change `Timestamp` to 64-bit nanoseconds: the range is 1677 to 2262, and every caller of `from_nanos` and `as_nanos` changes.
- Change `Timestamp` to seconds and nanoseconds: every caller of `from_nanos` needs a fallible conversion.
- Keep the clock read inside the critical section: the section then includes the conversion of ticks.

## Consequences

A UTC read that runs while `set_realtime` steps the clock can use a monotonic reading from just before the step with the new correction. The result is then the new UTC at that earlier instant, earlier than the stepped value by at most the duration of the read. Each result is complete: no read mixes an old and a new correction.

`RealtimeStatus::correction_nanoseconds` changed type and meaning (it is `u32` and the seconds are separate). This is a breaking change before 1.0. No migration layer exists.

## References

- [Issue 1086](https://github.com/xila-project/core/issues/1086)
- [`subsystems/time/src/manager.rs`](../../subsystems/time/src/manager.rs)
- [`subsystems/time/src/realtime.rs`](../../subsystems/time/src/realtime.rs)
- [0029. Separate monotonic time from adjustable UTC](0029-clock-domains.md)
- [0344. Link a Cortex-M probe to check Core size](0344-link-a-core-size-probe.md)
