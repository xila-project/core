# Crash reports

The `xila-crash` crate defines the `XCR1` crash record and keeps it across a reset.
It follows [decision 0068](../../documentation/decisions/0068-retained-crash-report.md)
and [issue 900](https://github.com/xila-project/core/issues/900).

## Retention across a reset

The board owns the retained memory. The crate never allocates it. A board places a
record slot and a 16-byte boot guard in memory that a reset does not clear:

| Target | Memory | Section |
| --- | --- | --- |
| ESP32 and ESP32-S3 | Real-time clock slow memory | `.rtc_slow.persistent` |
| ESP32-C6 and ESP32-P4 | Real-time clock fast memory | `.rtc_fast.persistent` |
| nRF52840 | Top of SRAM, outside the bootloader area | `.crash_record` |

The panic handler writes the record with `Writer`, or with `RawWriter` when another core
can hold a reference to the slot. The writer clears the magic first and writes it last,
after the checksum. A reset during the write leaves no valid record. A power loss
leaves unspecified bytes, which fail the magic or the checksum check.

At boot, the board validates the slot with `Record::read` and fills the reset reason with
`complete_reset_reason`. For a watchdog or brownout reset without a record, the board writes
a record with `RecordKind::WatchdogReset` or `RecordKind::AbnormalHardwareReset`. The
slot stays valid until the board calls `invalidate`. The board calls it after
`persistence::import` stored the report in `/system/crashes/`. A reset between the two steps
imports the report again instead of losing it.

`BootGuard` counts consecutive crashes. After `CRASH_LOOP_LIMIT` crashes, the import skips
the report and the board stops resetting.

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
