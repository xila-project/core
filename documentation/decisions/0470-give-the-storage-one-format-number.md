# 0470. Give the storage one format number

- Status: Accepted
- Date: 2026-12-28, extended to the records in the volume on 2026-12-31
- Source: Recorded ([Platforms #872](https://github.com/xila-project/platforms/issues/872), [#1600](https://github.com/xila-project/core/issues/1600))
- Crates: xila-version, xila-console-protocol
- Review trigger: a firmware can convert the storage of an older format, or a board has a second volume with its own format

## Context

An update can keep the storage of a board. If the new firmware cannot read this storage, Xila does not start. The program that updates the firmware cannot see this before the update. The partition table does not show the formats. The records of decision record 0438 have versions, but a program must then read LittleFS and the code store of the board.

## Decision

`xila_version::STORAGE_FORMAT` is one number for all persistent formats that an update keeps together: the volume, the code store, and the records in the volume that the system needs.

A change of one of these formats that an older or a newer firmware cannot read increases the number by one. A field that an older firmware can ignore does not change it. The comments of the record versions name this rule.

The account records are the example. Since record 0456, a firmware does not read the accounts of an earlier one. Xila starts and reads the volume, but nobody can sign in, and the device refuses a new first account.

| Number | Change |
| ------ | ------ |
| 1      | The versions of record 0438 |
| 2      | One record for each account (record 0456) |

A program that updates the firmware compares the number of the new firmware with the number of the installed one. When the numbers differ, it must not keep the storage: it stops, or it installs the firmware with a new storage image after the user agrees to lose the files.

The number has two readers. The release files of a firmware have it, and a board gives it in the answer to `Describe`, as the property `STORAGE_FORMAT` (10). It belongs to the firmware and says nothing about the content of the volume. `Describe` thus gives it before the sign-in.

A missing number means "unknown". An older firmware does not have the property. A program must then not say that the storage is compatible.

## Alternatives that were rejected

- One number for each format. An update keeps or erases both, so a program needs only one answer.
- The Xila version. Most versions do not change the storage, and a development build can change it without a new version.
- Read the volume over the boot loader. Each program then needs a reader for LittleFS and for the code store.

## Impact on the design priorities

- RAM: no static RAM.
- Flash memory: Core only has constants. The responder of Applications sends one more property.
- Security and stability: an update can refuse a firmware that cannot read the storage. A number that stays the same after such a change locks the user out of the device. No test finds a format change without a new number: the author and the reviewer must check it.
