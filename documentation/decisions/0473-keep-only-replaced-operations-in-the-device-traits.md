# 0473. Keep only the operations that a device replaces in the device traits

- Status: Accepted
- Date: 2026-12-29
- Source: Recorded ([workspace #21](https://github.com/xila-project/workspace/issues/21))
- Crates: `xila-file-system`, `xila-little-fs`, `xila-virtual-file-system`
- Related: [0019. Use one polling contract for device input and output](0019-polling-input-output.md), [0434. Keep the synchronous adapters outside of the operation traits](0434-keep-the-synchronous-adapters-outside-of-the-operation-traits.md)
- Review trigger: A driver has a hardware function that writes a pattern or a list of buffers, and a caller needs it.

## Context

`BaseOperations` and `DirectBaseOperations` had three default methods that repeat `read` or `write`: `read_until`, `write_pattern` and `write_vectored`. As decision 0434 explains, the compiler builds a default method again for each device and each file system.

- `write_vectored` had no caller and no replacement in Core.
- `write_pattern` had one caller: LittleFS used it to clear a block when a device has no `ERASE` command. Only memory devices, disk image files and the drive of the browser have no `ERASE` command. All flash memory drivers and the SD card driver have it. The Nordic flash memory driver of Platforms and the disk image file of Tools replaced the method.
- `read_until` had no replacement in Core except the pipe. Only `File::read_until` and `SynchronousFile::read_until` called it, and no program used these two methods.

The backlight device of Platforms also replaced the three methods, but it only forwarded the calls to its screen.

## Decision

- The three methods and their synchronous adapters are removed.
- `File::read_until`, `SynchronousFile::read_until` and `SynchronousFile::write_vectored` are also removed.
- LittleFS clears a block with writes of 256 zero bytes. The buffer is in a function that is not inline. A device with an `ERASE` command thus uses no stack for it.

## Impact on the design priorities

Setup: measured on 2026-12-29 on Core `163b589`, with rustc 1.100.0 and the profile `release-embedded`. The boards are the complete firmware of Platforms with the update of https://github.com/xila-project/platforms/pull/908. The numbers are the sum of the code, the constants and the initial data, in bytes. No number comes from hardware.

| Flash memory | Before | After | Change |
| --- | ---: | ---: | ---: |
| Size probe, default | 188,484 | 187,440 | -1,044 |
| Size probe, graphics | 600,552 | 599,608 | -944 |
| Size probe, multicast DNS | 209,404 | 208,432 | -972 |
| Arduino Nano 33 BLE | 357,772 | 352,948 | -4,824 |
| WT32-SC01 Plus, application image | 2,879,520 | 2,870,432 | -9,088 |

- RAM: no static variable changes its size. The stack frame of the erase callback decreases from 64 to 48 bytes on the WT32-SC01 Plus. The function that clears a block has a frame of 336 bytes, but no board calls it.
- CPU time: LittleFS makes 16 writes to clear a block of 4,096 bytes. A memory device and the drive of the browser had 4,096 writes of one byte before. A disk image file had one write. On a computer, a block of a disk image file takes 15 to 19 microseconds instead of 10 to 13 microseconds. The time to build a disk image of 64 MiB does not change measurably.
- Security and stability: the content of the storage does not change. An error, a pending write or a partial write still stops the clear operation with `LFS_ERR_IO`.

## Alternatives that were rejected

- Put the methods in an extension trait, as decision 0434 does for the adapters. No caller needs the methods.
- A buffer of 512 bytes. It is as fast as the earlier code for a disk image file, but it uses more stack on each device without an `ERASE` command. The power cut tests of the accounts also cut after each half of a block of 512 bytes, which needs writes of 256 bytes.
- An `ERASE` command that writes zeros in the devices without an erase. Each such device then needs the same loop.

## Consequences

A program that needs a line reads one byte at a time until the end of the line, as the account recovery and the package command do.

A device cannot replace the loop that clears a block. A device that can clear a block faster must have an `ERASE` command.
