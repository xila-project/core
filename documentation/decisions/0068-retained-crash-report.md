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

Measured on 2026-12-06 with the Core size probe (`tools/size_probe`, `thumbv7em-none-eabihf`, `release-embedded`, Rust 1.97.0, `crash` feature of `xila` on or off). The probe calls the capture writer, the boot guard, `persistence::import`, `list`, `read` and `clear`. The values are section sizes of the linked probe. The record slot itself is board memory and is not part of them.

| Probe | Flash (`.text` + `.rodata` + `.data`) | Static RAM (`.data` + `.bss`) |
| --- | ---: | ---: |
| `crash` off | 187,848 B | 172 B |
| `crash` on, capture and boot guard only | 190,104 B (+2,256 B) | 252 B (+80 B) |
| and `persistence::import` | 202,972 B (+15,124 B) | 268 B (+96 B) |
| and `list`, `read` and `clear` | 205,276 B (+17,428 B) | 268 B (+96 B) |

- RAM: the feature adds 96 B of static RAM for the active task slots. The retained slot (4,112 B on ESP32-S3) is in real-time clock memory and uses no heap or primary RAM. Capture uses no heap and no second copy of the record on the stack.
- Flash memory: the capture path costs about 2.3 KB. Import costs about 12.9 KB, which is the file system and permission code that it reaches. A board with little flash leaves the `crash` feature off and then links none of it.
- CPU time: the active task slot is set around each task poll. Import runs once at boot and only when the slot holds a valid record.
- Security and stability: a record is accepted only with a valid magic, version, length and checksum. Reports are readable by `root` and the `sudo` group only.
- Maintainability: one record format and one writer serve every target.

## Alternatives that were rejected

Writing the full report through the file system in the panic handler would depend on services that might have failed.

## Consequences

The boot path can reject partial records. Retention requires platform support. The current log snapshot is empty while the log ring is absent.

## References

- [Issue 900](https://github.com/xila-project/core/issues/900)
- [`subsystems/crash/src/record.rs`](../../subsystems/crash/src/record.rs)
- [`subsystems/crash/src/persistence.rs`](../../subsystems/crash/src/persistence.rs)
