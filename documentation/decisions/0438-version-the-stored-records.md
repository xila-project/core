# 0438. Version the file attributes and the code store records

- Status: Accepted
- Date: 2026-12-26
- Crates: xila-little-fs, xila-code-store
- Amends: [0400](0400-store-immutable-images.md), the record of a slot
- Review trigger: a field must change its meaning, or the unknown part of an attribute record must survive a write.

## Context

LittleFS stores 48 bytes of Xila attributes for each entry. The record had no version, and a reader refused each other size. The code store record of a slot also had no version, and the reader did not check its unused bytes. After the first release, neither format could change without the loss of the storage of a device that returns to an older version.

## Decision

### LittleFS attributes

The record stays 48 bytes. All integers are little endian. The crate builds only for a little-endian target, because the record is the memory of a structure.

| Offset | Bytes | Field                              |
| ------ | ----- | ---------------------------------- |
| 0      | 8     | inode                              |
| 8      | 32    | creation, modification, access and status times, 8 bytes each |
| 40     | 2     | user                               |
| 42     | 2     | group                              |
| 44     | 2     | permissions                        |
| 46     | 1     | kind                               |
| 47     | 1     | version, 1. Zero is not a version. |

A later version can only add fields after byte 47. It increases the version. A field that an older version must not ignore needs another attribute or a new LittleFS format of Xila.

A reader refuses a record that is shorter than 48 bytes, a longer record of version 1 and the version zero. It reads the known part of a longer record of a later version.

A write by an older version stores 48 bytes with version 1. The added fields are lost. The later version sees this from the version and the size. To keep the added fields, each open file needs a buffer for the largest attribute of LittleFS, 1022 bytes, and the present buffer has 48 bytes. An open file does not get the size of the record. It does not refuse a longer record of version 1.

### Code store

Byte 13 of the record of a slot is the version, 1. A reader refuses each other version, and each unused byte that is not zero: byte 14 and bytes 53-59. The size stays 64 bytes. The record does not grow by additive fields: a change of the record is a new version. The bank header gets no version. Its records have one.

## Alternatives that were rejected

- Explicit encoding of each integer of the attributes. It adds code, and Xila has no big-endian target.
- A version 0 that stays valid. It keeps a second form of the record before the first release.
- A wider record of the code store for longer digests. The digest suite byte already identifies the algorithm, and the accepted suite has 32 bytes.

## Impact on the design priorities

- RAM and flash memory: no additional stored byte and no additional static RAM. The checks add some instructions. Not measured.
- Stability: a later version can add attributes without the loss of the volume on a return to this version.

## Consequences

- A volume and a code store that were made before this change give an error for corrupt data. Make the storage image again, and erase the first 8192 bytes of the code store.
- Platforms and tools must use this Core revision for both the firmware and the image tool, or the firmware refuses the image.
