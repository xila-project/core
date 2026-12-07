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

The 2026-12-06 measurements used a local change to `tools/size_probe` that is absent from the repository. The change enabled or disabled the `crash` feature of `xila` and called the capture writer, the boot guard, `persistence::import`, `list`, `read` and `clear`. The build used Rust 1.97.0, target `thumbv7em-none-eabihf` and profile `release-embedded`. The values are section sizes of the linked probe and exclude the board's retained memory.

| Probe | Flash (`.text` + `.rodata` + `.data`) | Static RAM (`.data` + `.bss`) |
| --- | ---: | ---: |
| `crash` off | 187,848 B | 172 B |
| `crash` on, capture and boot guard only | 190,104 B (+2,256 B) | 252 B (+80 B) |
| and `persistence::import` | 202,972 B (+15,124 B) | 268 B (+96 B) |
| and `list`, `read` and `clear` | 205,276 B (+17,428 B) | 268 B (+96 B) |

- RAM: the feature adds 96 B of static RAM for the active task slots. In [draft Platforms pull request 248](https://github.com/xila-project/platforms/pull/248), the ESP32-S3 reserves 4,112 B in real-time clock slow memory for the record slot and boot guard. Capture uses no heap and no second copy of the record on the stack.
- Flash memory: the capture path costs about 2.3 KB. Import costs about 12.9 KB, which is the file system and permission code that it reaches. A board with little flash leaves the `crash` feature off and then links none of it.
- CPU time: the active task slot is set around each task poll. Import runs once at boot and only when the slot holds a valid record.
- Security and stability: a record is accepted only with a valid magic, version, length and checksum. Reports are readable by `root` and the `sudo` group only.
- Maintainability: one record format and one writer serve every target.

### Earlier board measurements

On 2026-11-27, the board measurements recorded 4,112 of 8,192 B in real-time clock memory and 109 of 128 B of DRAM statics. The Nano 33 BLE message record used the last 256 B of SRAM. [Core issue 900](https://github.com/xila-project/core/issues/900) and [Core pull request 902](https://github.com/xila-project/core/pull/902) record the setup.

On the same date, the firmware grew by 60,080 B before the review fix. Replacing `sort_unstable` with an insertion sort reduced the identifier sort from 9,084 B to 96 B and met the 4 KiB code-size target. The final WT32-SC01 Plus image in that measurement was 3,950,368 of 4,194,304 B.

## Alternatives that were rejected

Writing the full report through the file system in the panic handler would depend on services that might have failed.

## Consequences

The boot path can reject partial records. Retention requires platform support. The current log snapshot is empty while the log ring is absent.

## References

- [Issue 900](https://github.com/xila-project/core/issues/900)
- [`subsystems/crash/src/record.rs`](../../subsystems/crash/src/record.rs)
- [`subsystems/crash/src/persistence.rs`](../../subsystems/crash/src/persistence.rs)
