# 0418. Report the size and the free space of a volume

- Status: Proposed
- Date: 2026-12-25
- Source: Recorded ([Core #1177](https://github.com/xila-project/core/issues/1177))
- Crates: `xila-file-system`, `xila-little-fs`, `xila-virtual-file-system`, `littlefs2-sys`
- Related: [0044. Mount device nodes on a memory file system](0044-volatile-device-mount.md), [0360. Yield to the executor during long file system operations](0360-yield-during-file-system-operations.md)
- Review trigger: A volume has so many files that one count on internal flash holds the executor for more than 100 ms, the host of WebAssembly guests offers the function, or a file system with a stored free block count is added.

## Context

A program could not find out how much space a volume has. An installer, a
download or a file manager only saw the error of a write to a full volume.

LittleFS stores no free block count. Its function `lfs_fs_size` walks the
metadata of the volume and also the block list of each file. It reads one block
for each two data blocks of a file. The time thus increases with the stored
data, and a large card needs minutes.

## Decision

The trait `FileSystemOperations` has the function `get_volume_statistics`. It
returns the block size, the number of blocks and the number of free blocks. The
virtual file system gives it for a path, for a path beneath a root, for a pinned
directory and for an open file. The Cargo feature `volume_statistics` adds all
of it and is off by default.

- **LittleFS** counts the blocks at each call. The Xila copy of LittleFS has a
  small change behind the C definition `XILA_VOLUME_STATISTICS`, which only the
  Cargo feature sets: during `lfs_fs_size`, the number of blocks of a file is
  calculated from its size. The count then reads only metadata. The result is
  the same, but the count does not find damage in the block list of a file.
- **The memory file system**, which also holds the device nodes, has no fixed
  size. It uses the default of the trait, which returns `Unsupported`. A pipe
  and a device return `Unsupported` too. No file system returns a false zero.
- **FAT** has no driver in Core.
- **The value is an estimate.** Another task can write immediately after the
  call, and a file needs metadata blocks too. The interface says this.
- **No copy is kept.** The call charges 8 units of the yield budget of record
  0360 before the count, so other tasks can run first. The count itself does not
  yield, because LittleFS holds its lock.
- **Permissions.** A task needs the permission to search each directory of the
  path, as for the metadata of a file. It needs no permission on the entry. The
  free space of a volume is thus not a secret between the users of a device.
- **Guests.** `get_volume_statistics_beneath` limits a path to the directory of
  a guest. A guest cannot ask for a volume outside its directories. This change
  offers nothing to a WebAssembly guest. The host must limit the calls before it
  offers the function, for example with the last result for some seconds.
  Without a limit, a guest that calls the function in a loop gives the other
  tasks only one pass between two counts.

## Impact on the design priorities

Setup: 2026-12-25, Rust 1.100. A host test counts the reads of a volume of
2048 blocks of 4096 bytes (8 MiB). The volume holds 30 directories and 301
files. The time is calculated and not measured on a board. The time of the
driver comes in addition.

| Storage | Reads for one count | Bytes | Time |
| --- | ---: | ---: | ---: |
| Flash, 4 data lines, 40 MHz, 40 clock cycles before each read | 11,543 | 291,152 | 26 ms |
| Flash, 1 data line, the same clock | 11,543 | 291,152 | 70 ms |
| microSD card, each read loads its sector | 11,222 sectors | 5,745,664 | 3.4 to 4.5 s |
| microSD card, the driver keeps the last sector | 1,366 sectors | 699,392 | 0.4 to 0.6 s |

The cache has 256 bytes for the flash memory and 512 bytes for the card. A
sector needs 0.3 to 0.4 ms, an estimate from the board test of
[Platforms #220](https://github.com/xila-project/platforms/issues/220), which
also describes the change of the driver.

- RAM: no static RAM (`thumbv7em-none-eabihf`). The call uses the cache that
  the mount already has.
- Flash memory: the feature adds 632 bytes (`thumbv7em-none-eabihf`,
  `release-embedded`, clang 22). Without the feature, the binary is
  identical to the build without this change.
- Watchdog: one count is one pass of the executor. The WT32-SC01 Plus has a
  watchdog of 60 s, so a pass must stay below 45 s (Platforms record 0042). In
  proportion to the table, this is about 3,000 files on a card, or 24,000 files
  when the driver keeps the last sector.
- Security: see the permissions above.
- Maintainability: one more local change to LittleFS.

## Alternatives that were rejected

- Keep the free block count in RAM and change it at each write. It adds static
  RAM and code to each write path, and an error stays until the next restart.
- Use `lfs_fs_size` without the change. The read time increases with the stored
  data.
- Fill the read cache of LittleFS with the bytes before each step in a directory
  log. LittleFS searches this log backward and reads 16 bytes for almost each
  step. With this change, one count of the volume above needs 2,137 reads, but
  it transfers 490,352 bytes. The calculated time increases from 70 to 100 ms on
  a flash memory with one data line, and stays at 26 to 27 ms with four. It also
  adds 88 bytes to each build. The driver of a card can avoid the repeated
  sector loads without a change of LittleFS.
- Count in steps with a yield between them. A write between two steps makes the
  result wrong, and the state of the walk needs RAM.
- Add a control command. The control commands of a file go to a device. A
  volume is not a device of the caller, and a command needs an encoding.

## Consequences

- An update of LittleFS must keep the change of `lfs_ctz_traverse`. The file
  `XILA.md` of the library describes it. A test compares the count with a walk
  through each block, and a test limits the reads.
- A count holds the executor, so all tasks of the device wait. Call it on a user
  action only.
- A file system outside this repository returns `Unsupported` until it
  implements the function.
- The native interface and the host of WebAssembly guests can use the functions
  in later changes.

## References

- [`libraries/littlefs2_sys/XILA.md`](../../libraries/littlefs2_sys/XILA.md)
- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
