# 0063. Keep the hardware real-time clock separate from the timer source

- Status: Accepted
- Date: 2026-11-25
- Source: Recorded ([Pull request 887](https://github.com/xila-project/core/pull/887))
- Crates: `time`, `device`, `peripherals`, `drivers_peripherals`
- Review trigger: A supported real-time clock cannot represent UTC or signal validity.

## Context

A hardware real-time clock (RTC) can retain civil time while the system is off. It does not replace the timer used for elapsed time.

## Decision

Expose an RTC device with typed read and write commands. Store UTC and report whether the stored value is valid. Use the RTC to initialize or persist civil time.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Using the RTC as a scheduler clock would let a wall-clock adjustment affect task deadlines.

## Consequences

A privileged writer can update the stored time. Firmware can run without a valid RTC value. The device payload is 16 bytes with no padding on 32-bit and 64-bit targets (i64 seconds, u32 nanoseconds, validity byte, reserved; [pull request 887](https://github.com/xila-project/core/pull/887), 2026-11-25).

## References

- [`subsystems/time/src/real_time_clock.rs`](../../subsystems/time/src/real_time_clock.rs)
- [0029. Separate monotonic time from adjustable UTC](0029-clock-domains.md)
