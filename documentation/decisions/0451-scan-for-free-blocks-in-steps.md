# 0451. Scan for free blocks in steps

- Status: Accepted
- Date: 2026-12-26
- Source: Recorded ([Core #1496](https://github.com/xila-project/core/issues/1496))
- Crates: `xila-file-system`, `xila-little-fs`, `xila-virtual-file-system`, `littlefs2-sys`
- Related: [0360. Yield to the executor during long file system operations](0360-yield-during-file-system-operations.md), [0418. Report the size and the free space of a volume](0418-report-the-size-and-free-space-of-a-volume.md)
- Review trigger: LittleFS 3 becomes stable, a board measurement shows a step of more than 100 ms, or programs change the metadata of a large volume so often that the scan starts again four times.

## Context

LittleFS stores no list of free blocks. Before an allocation, it reads the block
list of each file and marks the used blocks in the lookahead window. One write
of one block can start this scan. The scan holds the lock of the file system and
does not yield, so all tasks of the executor wait.

A block list needs one read for each two blocks of data. This is the minimum of
the format: only the next block points to a block with an odd number.

One scan covers one window. When the window is full, LittleFS scans the next one
in the same call. After a mount, the window starts at a position that LittleFS
derives from the metadata. On a volume with much data, the first write can thus
scan many full windows.

## Decision

The Cargo feature `stepped_block_scan` does the scan in short steps, before the
write. It is off by default.

- **LittleFS.** The Xila copy has the function `lfs_fs_scan_step`. It does about
  64 reads of a block list, or 8 files of a directory, and keeps its position in
  the mount. The window stays empty until the last step.
- **Changes between two steps.** Each program operation starts the scan again,
  because a commit can move a file to a part of the tree that the scan already
  passed. An allocation does its own complete scan, which also starts the steps
  again.
- **Limit of the wait.** After four such changes, the next write that needs the
  scan does it without steps. With one waiting write, this is that write. With
  more than one, it is the write that runs first. A task that writes again and
  again on a volume that is almost full can thus delay another write more than
  one time, and there is no limit for each write.
- **Old openings.** A file that is open for reading keeps its blocks after another
  task replaced the file. The steps mark these blocks too.
- **Interrupted changes.** There are no steps while a move, an orphan or a wrong
  list of directories (core#1575) waits for a repair. The write scans as before.
- **Full windows.** After the first full window, one pass counts the used blocks
  of each region in the memory of the window. The scan continues at the first
  region with a free block. The count is only a hint. `NoSpace` needs a scan of
  all windows.
- **Virtual file system.** `File::write` calls `prepare_write` of the file
  system and yields after each step, before it takes a lock. It does no steps when
  a yield is not possible: under `task::block_on`, and under the graphics lock.
  The write then scans as before.
- **No space.** A write with steps returns `NoSpace` before it changes the file.
  A later close thus keeps the data of the previous writes.

LittleFS 3 (branch `v3-alpha`, not stable) uses the same method: `lfs3_fs_gc`
has steps, and an allocation checkpoint between two steps starts the walk again.
LittleFS 2.11.3 has only `lfs_fs_gc`, which does the complete scan in one call.

## Impact on the design priorities

A program for the computer counts the reads of the LittleFS sources on a device
in RAM. Blocks have 4096 bytes and files have 16 MiB. No number comes from a
board.

| Data on the volume | Reads, cache of 256 bytes | Reads, cache of 512 bytes | Longest step (reads) |
| --- | ---: | ---: | ---: |
| 301 small files, 30 directories, volume of 8 MiB | 13,773 | 13,649 | 606 |
| 8 MiB | 1,183 | 1,182 | 101 |
| 64 MiB | 9,012 | 9,009 | 200 |
| 256 MiB | 34,878 | 34,860 | 290 |
| 1 GiB | 140,628 | 140,608 | 417 |

The volume of the last four rows has 2 GiB. The size of the cache changes the
number of blocks in one window, not the reads of one scan.

The second table shows a mount of a volume of 2 GiB with 1 GiB of data, then 64
MiB of new data in writes of 4096 bytes. The cache has 512 bytes.

| Option | Longest call (reads) | All reads | RAM | Flash memory |
| --- | ---: | ---: | ---: | ---: |
| Present state | 6,138,008 | 6,847,469 | 0 | 0 |
| Lookahead of 4 KiB | 818,408 | 1,109,648 | 3.5 KiB | 0 |
| Lookahead of 64 KiB, the complete volume | 136,408 | 284,145 | 63.5 KiB | 0 |
| `lfs_fs_gc` one time before the write | 6,001,608 | 6,847,338 | 0 | not measured |
| Blocks of 32 KiB | 24,984 | 158,129 | 0 | 0 |
| Steps | 286 | 1,121,901 | 24 bytes for each mount | about 1.5 to 1.9 KB |
| Steps and blocks of 32 KiB | 566 | 158,915 | 24 bytes for each mount | about 1.5 to 1.9 KB |

A sector of a microSD card needs 0.3 to 0.4 ms (estimate of
[Platforms #220](https://github.com/xila-project/platforms/issues/220)). With one
sector for each read, the first write of the present state thus holds the
executor for 31 to 41 minutes, and a step for about 0.1 s. A watchdog of 60 s
stops the board before the first write is complete.

- RAM: 24 bytes for each mount with the feature, and 0 bytes without it.
- Flash memory: the C object grows by 1,544 bytes with `-Oz` and 1,908 bytes with
  `-Os` (`thumbv7em-none-eabihf`, clang 22). The Rust part is not measured.
  Without the feature, there is no code.
- CPU time: a scan has some more reads, because each step reads its directory
  again. A volume with full windows needs fewer reads.
- Power cuts: the steps only read, and their state is only in RAM. A power cut
  has the same effect as before.
- Stability: an error in the scan can give a used block to a new file. A random
  test compares each result with a complete walk of the tree, with changes, old
  openings and power cuts between the steps.
- Maintainability: about 350 lines of C in the copy of LittleFS. An update must
  compare them with `lfs_fs_traverse_`.

## Alternatives that were rejected

- **A larger lookahead.** Each scan has the same length, and 64 KiB of RAM is not
  possible on small boards.
- **`lfs_fs_gc` when the device is idle.** The complete scan holds the executor at
  another time, and a full window stays full.
- **Larger blocks.** The best option for the total number of reads, and
  compatible with the steps. A directory then uses 64 KiB, a small file uses 32
  KiB, and present cards need a new format. This is a choice for the board.
- **A map of free blocks in the storage.** It changes the format of LittleFS and
  adds a write to each allocation.
- **Continue the scan after a change.** The scan must then follow each moved
  reference. An error in that code damages files.

## Consequences

- Some operations still scan without steps when the window is empty: the first
  part of `File::write_to_path`, which must not yield after the truncation, the
  creation of a directory, a close or a flush that moves data, and a write
  through `SynchronousFile` or `task::block_on`.
- A write can take as long as before. Only the other tasks run in the meantime.
- A volume that is completely full needs a scan of all windows for each write
  that fails.
- The steps stop at a window with one free block. On a fragmented volume, a write
  that needs more blocks scans the next windows in one call. For 9 blocks, this
  was up to 229,709 reads. A write of one new block does not have this limit.
- Boards enable the feature in Platforms. It has a use for a volume with much
  data. A scan of 8 MiB on internal flash is short.
- The steps need the fix of `lfs_dir_getslice` that `XILA.md` describes. Without
  it, a scan during a rename can miss the data of a file.

## References

- [`libraries/littlefs2_sys/XILA.md`](../../libraries/littlefs2_sys/XILA.md)
- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
