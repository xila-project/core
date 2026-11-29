# 0300. Use LittleFS as the block storage backend

- Status: Accepted
- Date: 2024-09-26
- Source: Recorded ([Commit `3dcdd99c`](https://github.com/xila-project/core/commit/3dcdd99c28a1159308ac6035f522eabcee39620e), [Core #35](https://github.com/xila-project/core/pull/35), [Core #859](https://github.com/xila-project/core/issues/859), [Platforms #9](https://github.com/xila-project/platforms/issues/9), [Tools #8](https://github.com/xila-project/tools/pull/8))
- Crates: `xila-little-fs`
- Review trigger: A different file system meets the target memory, recovery and image requirements.

## Context

The first integration wired LittleFS to Xila's block device through callbacks. Commit `3dcdd99c` of 2024-09-26 started the implementation, and Core #35 merged it on 2024-10-08. The earlier native file system used host file operations and could not serve as a raw block storage backend.

On 2026-11-10 the maintainer selected a writable LittleFS partition in the internal flash for the first embedded platform, the Arduino Nano 33 BLE. On 2026-11-24 the maintainer confirmed LittleFS for removable cards: the microSD card is storage for Xila only, and FAT is not wanted (Core #859 was closed as not planned).

## Decision

Use LittleFS for block storage and adapt its operations to the Xila file system traits. Keep block access behind callbacks.

## Impact on the design priorities

RAM, flash memory and processor time for the initial choice were not measured. Measured deployments: the WT32-SC01 Plus mounts its storage partition with 4096-byte blocks and 3312 blocks (13,565,952 bytes at 0x310000), a 256-byte cache and `block_cycles` 500 (Tools #8, 2026-11-22). The Arduino Nano 33 BLE gives LittleFS a 512 KiB region from 0x80000 to 0x100000 with 4 KiB blocks. LittleFS stays safe when power is lost during a write. Flash pages endure about 10,000 erase cycles, so Core lets callers set `block_cycles` for wear levelling (Core #636) and the firmware sets it to 500 as a safety net. Reusing LittleFS avoids designing and maintaining a persistent storage format.

## Alternatives that were rejected

- FAT or exFAT on removable cards: rejected on 2026-11-24 (Core #859, Platforms #9). FAT has no journal, so a power loss during a write can corrupt the file system. The card is storage for Xila only; exchanging files with a computer through the card is not needed. Reopen Core #859 when a use case needs cards that a computer reads.
- A read-only LittleFS image in internal flash: rejected on 2026-11-10 for the first embedded platform. Nothing persists: no account creation and no saved settings.
- A read-only image plus a small writable partition: rejected for now on 2026-11-10. It needs two mounts and more work at once. The maintainer noted that it is the most durable option in the long term.
- The earlier native implementation depended on host file operations and could not serve as a raw block storage backend.

## Consequences

Xila must translate file attributes and errors at the file system boundary. The LittleFS implementation depends on the semantics of the block device callbacks. The SD card uses 4096-byte blocks: with 512-byte blocks, LittleFS sizes its lookahead bitmap from the 256-byte cache and reads the whole file tree after each 2 MiB of new data, and small blocks slow down reads (Platforms #9, 2026-11-24).

## References

- [First LittleFS integration, commit `3dcdd99c` of 2024-09-26](https://github.com/xila-project/core/commit/3dcdd99c28a1159308ac6035f522eabcee39620e)
- [Core #35, Feature/Virtual file system, merged 2024-10-08](https://github.com/xila-project/core/pull/35)
- [Core #859, Add a FAT file system for removable cards, closed as not planned on 2026-11-24](https://github.com/xila-project/core/issues/859)
- [Core #636, let callers configure block cycles](https://github.com/xila-project/core/pull/636)
- [Platforms #9, microSD design notes, littlefs only, 2026-11-24](https://github.com/xila-project/platforms/issues/9)
- [Tools #8, raw LittleFS images with a chosen block size, merged 2026-11-22](https://github.com/xila-project/tools/pull/8)
- [Current LittleFS callbacks](../../libraries/little_fs/src/callbacks.rs)
