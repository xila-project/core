# 0068. Capture crash reports without allocating

- Status: Accepted
- Date: 2026-11-27
- Source: Recorded ([Pull request 902](https://github.com/xila-project/core/pull/902))
- Crates: `crash`, `task`, `log`
- Review trigger: The retained record no longer fits a supported target's crash buffer.

## Context

A panic can occur when the heap or file system is unavailable. A reset can lose ordinary log and task state.

## Decision

Write a bounded, checksummed record to retained memory. Capture the active task without taking a lock. Import the report after boot and rotate reports by total storage size.

## Impact on the design priorities

- RAM: retained memory costs 4,112 of 8,192 bytes in the RTC region and 109 of 128 bytes of DRAM statics on the measured boards; the existing Nano 33 BLE crash buffer is 256 bytes in the last 256 bytes of SRAM ([issue 900](https://github.com/xila-project/core/issues/900) and [pull request 902](https://github.com/xila-project/core/pull/902), measured 2026-11-27).
- Flash memory: the firmware grew by 60,080 bytes before a review fix replaced the identifier sort (9,084 bytes with `sort_unstable`) by an insertion sort (96 bytes) to fit the 4 KiB code-size target; the final WT32-SC01 Plus image is 3,950,368 of 4,194,304 bytes.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Writing the full report through the file system in the panic handler would depend on services that might have failed.

## Consequences

The boot path can reject partial records. Retention requires platform support. The current log snapshot is empty while the log ring is absent.

## References

- [Issue 900](https://github.com/xila-project/core/issues/900)
- [`subsystems/crash/src/record.rs`](../../subsystems/crash/src/record.rs)
- [`subsystems/crash/src/persistence.rs`](../../subsystems/crash/src/persistence.rs)
