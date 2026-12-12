# 0367. Store UTC as seconds and nanoseconds and read file timestamps in seconds

- Status: Accepted
- Date: 2026-12-12
- Source: Recorded ([Core #1086](https://github.com/xila-project/core/issues/1086))
- Crates: `time`, `virtual_file_system`, `network`
- Review trigger: A supported time source needs a range or a resolution that 64-bit seconds and 32-bit nanoseconds cannot represent. Or a measurement on hardware shows that the interrupt mask time of a UTC read matters.

## Context

`time::Timestamp` was a signed 128-bit count of nanoseconds. The clock correction was a second 128-bit integer. Each `VirtualFileSystem::get_time` call:

1. read the monotonic clock inside the critical section, through `&dyn MonotonicClock`;
2. built a 128-bit nanosecond value and added the 128-bit correction with a checked addition;
3. divided the sum by one billion twice (quotient and remainder, `Timestamp::try_into_duration`), and discarded the nanoseconds, because `file_system::Time` stores whole seconds.

The supported microcontrollers are 32-bit. They have no instruction for 64-bit division, so every division is a software routine. The 128-bit shifts and comparisons expand to long instruction sequences and calls to `__aeabi_llsl` and `__aeabi_llsr`.

[Decision 0029](0029-clock-domains.md) separates monotonic time from UTC. This record keeps its rules. The monotonic clock stays independent of UTC steps. Elapsed time and deadlines still use the monotonic clock. A UTC correction still replaces the previous correction and never accumulates.

## Decision

- `Timestamp` holds `i64` seconds and `u32` nanoseconds, like `core::time::Duration`. The nanoseconds are always in `0..1_000_000_000`. A time before the epoch has negative seconds and positive nanoseconds. The derived ordering is correct because the seconds come first.
- `Timestamp` offers `new`, `from_seconds`, `seconds`, `subsecond_nanoseconds`, `checked_add` and `checked_sub` with a `Duration`, and `try_into_duration`. `as_nanos` returns an `i128` for callers that need one number (for example, the SNTP offset logic). `from_nanos` and `try_as_seconds` do not exist any more. No compatibility layer replaces them.
- `RealtimeStatus` holds the correction as `correction_seconds` (`i64`) and `correction_nanoseconds` (`u32`). The fields are private and have read-only accessors. The correction is the UTC at the monotonic epoch. `RealtimeStatus::timestamp_at` and `seconds_at` compute UTC for a monotonic reading. The TLS clock and the real-time clock write-back use them instead of their own arithmetic.
- `Manager::realtime_seconds` returns the whole seconds of UTC. It adds the seconds and checks whether the nanoseconds carry into the next second. `VirtualFileSystem::get_time` uses it at every call site.
- `Manager::realtime_now`, `Manager::realtime_seconds` and `Manager::set_realtime` read the monotonic clock before the critical section. The critical section of a read copies the correction (12 bytes of data and a validity test). The critical section of `set_realtime` stores the new status.
- `EmbassyClock` converts ticks with 64-bit arithmetic. It reduces `10^9 / TICK_HZ` to lowest terms at compile time. The reduced denominator is 1 for 1 MHz and 1 GHz and a power of two for 32,768 Hz and 16 MHz. A compile time assertion proves that the product cannot overflow.

## Impact on the design priorities

Setup for all numbers: measured on 2026-12-12 with the size probe of [decision 0344](0344-link-a-core-size-probe.md), target `thumbv7em-none-eabihf`, profile `release-embedded`, default features. Base: Core `56d32ab2`, measured for the change of #1223. The follow-up #1228 does not change `.text`. Compiler: rustc 1.100.0. C compiler: Debian Clang 19.1.7, not the pinned Clang, so the absolute `.text` differs from `baseline.json` by a few hundred bytes. Symbol sizes come from `llvm-nm --size-sort`. Instruction counts come from `llvm-objdump`. No number comes from hardware.

- RAM: static RAM (`.data` plus `.bss`) of the probe is 140 bytes before and after. The manager is a runtime value, so its size is not static data and was not measured. The correction changes from one 16-byte integer to 12 bytes of data. `Timestamp` stays 16 bytes.
- Flash memory: probe `.text` falls from 175,524 to 174,724 bytes (-800). `.rodata` falls by 12 bytes. `VirtualFileSystem::get_time` falls from 860 to 164 bytes. With `Manager::realtime_now` and `Manager::realtime_seconds` forced out of line by a temporary probe change, `.text` falls from 175,836 to 175,228 bytes (-608), `get_time` falls from 748 to 80 bytes and `Manager::realtime_now` falls from 172 to 104 bytes. `Manager::realtime_seconds` is 124 bytes and shares a 62-byte lock function with `realtime_now`.
- CPU time: before, `get_time` was 268 instructions with 4 calls to `__aeabi_llsl`, 4 calls to `__aeabi_llsr` and 3 more calls. After, it is 30 instructions and calls only `Manager::realtime_seconds` and one 3-instruction outlined function. A seconds read has one software division, which is the division by the tick rate in `EmbassyClock::now` (60 bytes in both builds, one `__aeabi_uldivmod` at 1 MHz). For tick rates such as 16 MHz and 80 MHz, the previous tick conversion needed two such divisions. The new conversion needs one (checked on `thumbv7em-none-eabihf` with a stand-alone function, 80 bytes before, 72 bytes after). The time of one call was not measured on hardware.
- Security and stability: the range narrows from the 128-bit range to `i64` seconds (about 2.9 x 10^11 years in each direction). A value outside it fails with `Error::Overflow` when it is set or read, and the previous clock state stays. Host tests cover the boundaries, the carries and the borrows. `Timestamp::try_from` returns `Error::Overflow` if a `Duration` exceeds `i64::MAX` whole seconds.
- Maintainability: `Timestamp` has no 128-bit arithmetic of its own. The three places that repeated the correction arithmetic share `RealtimeStatus::timestamp_at` and `seconds_at`. `Manager` has one more function (`realtime_seconds`).

No 128-bit helper (`__multi3`, `__udivti3`, `__umodti3` and similar) is linked in the probe, before or after. Before the change, the compiler expanded the 128-bit operations inline and called the 64-bit shift helpers. After the change, no function of the three paths calls them.

## Alternatives that were rejected

- Keep 128-bit nanoseconds ([issue option 1](https://github.com/xila-project/core/issues/1086)): the file system pays for a range that it does not store.
- `i64` nanoseconds (option 2): the range ends in 2262, every division by one billion remains for the seconds, and a seconds-only read still needs the division.
- Keep the clock read inside the critical section: the section then includes the call through `&dyn MonotonicClock` and the conversion of ticks.
- Read the sub-second part in the tick domain for `realtime_seconds`: the carry would not need the nanosecond conversion, but `MonotonicClock` would need a second method that returns ticks. The saving is a multiplication, and the trait gets more complex.

## Consequences

A UTC read that overlaps a clock step can combine a monotonic reading from before the step with the new correction. Its result can be earlier than the stepped value by up to the duration of the read. This duration includes time between the monotonic read and the lock. An interrupt or a higher-priority executor can preempt the reader, and work on another core can delay access to the lock. Each read uses one complete correction. If one backward step of size D lies between two reads that do not overlap, the later read is at least the earlier read minus D.

Concurrent `set_realtime` calls take their monotonic samples before they acquire the lock. An update with an older sample can acquire the lock and store its status last. The value of `synchronization.at_monotonic` can therefore go backwards across threads, executors or cores.

A custom `MonotonicClock` no longer runs inside a critical section. Its `now` may take longer, but it still must not block.

The time API changes before 1.0. Callers in Platforms and Applications use `Timestamp::new` or `Timestamp::from_seconds` in place of `Timestamp::from_nanos`, and `Timestamp::seconds` in place of `Timestamp::try_as_seconds`. Callers with a `Duration` use `Timestamp::try_from` and handle overflow. Callers read `RealtimeStatus` fields through accessors.

The time of one `get_time` call on an ESP32 board and on the nRF52840 is not measured. The maintainer measures it on a board.

## References

- [Issue 1086](https://github.com/xila-project/core/issues/1086)
- [`subsystems/time/src/manager.rs`](../../subsystems/time/src/manager.rs)
- [`subsystems/time/src/realtime.rs`](../../subsystems/time/src/realtime.rs)
- [0029. Separate monotonic time from adjustable UTC](0029-clock-domains.md)
- [0344. Link a Cortex-M probe to check Core size](0344-link-a-core-size-probe.md)
