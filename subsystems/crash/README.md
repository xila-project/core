# Crash reports

The `xila-crash` crate defines the `XCR1` crash record for boards that retain reports
across a reset.
It follows [decision 0068](../../documentation/decisions/0068-retained-crash-report.md)
and [issue 900](https://github.com/xila-project/core/issues/900).

**Status.** Platforms `main` retains `XCR1` reports on ESP32 and ESP32-S3
when the board's `crash` feature is enabled. The native example stores a pending
report on the host and imports it at the next start. These features are off by
default. The Nano 33 BLE and Raspberry Pi Pico 2 W retain separate crash messages
in SRAM. They do not use the `XCR1` record. See [Platforms pull request
248](https://github.com/xila-project/platforms/pull/248).

## Retention across a reset

A board that retains `XCR1` must provide a record slot and a 16-byte boot guard
in memory that a reset does not clear. Use the section for the target.

| Target | Memory | Section |
| --- | --- | --- |
| ESP32 and ESP32-S3 | Real-time clock slow memory | `.rtc_slow.persistent` |
| ESP32-C6 and ESP32-P4 | Real-time clock fast memory | `.rtc_fast.persistent` |
| nRF52840 | Top of SRAM, outside the bootloader area | `.crash_record` |

Write the record in the panic handler with `Writer`, or with `RawWriter` when another
core can hold a reference to the slot. The writer clears the magic first and writes
it last, after the checksum. A reset during the write leaves no valid record. The
magic and checksum checks reject invalid contents after a power loss.

At boot, validate the slot with `Record::read` and fill the reset reason with
`complete_reset_reason`. For a watchdog or brownout reset without a record, write
a record with `RecordKind::WatchdogReset` or `RecordKind::AbnormalHardwareReset`.
Call `invalidate` after `persistence::import` stores the report in `/system/crashes/`.
A reset between these steps leaves the record available to import again.

Use `BootGuard` to count consecutive crashes. After `CRASH_LOOP_LIMIT` crashes,
the import skips the report. The board must then stop resetting.

## Cargo features

| Feature | Effect |
| --- | --- |
| `persistence` | Adds `persistence`: import, list, read and clear reports in `/system/crashes/`. It needs the virtual file system and the task manager. |

The `crash` feature of the `xila` crate enables the record, `persistence` and the active
task tracking of the task manager. With the feature off, none of this code or data is linked.
The measured cost is in decision 0068.

## Tests

- `tests/retained_slot.rs` models the retained memory on the host. Only the slot and the
  boot guard bytes survive each simulated reset.
- `tests/persistence.rs` imports reports into a mounted file system.
