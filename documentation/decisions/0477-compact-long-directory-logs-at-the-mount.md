# 0477. Compact long directory logs at the mount

- Status: Accepted
- Source: [Platforms #938](https://github.com/xila-project/platforms/issues/938), [Core #1759](https://github.com/xila-project/core/issues/1759)
- Date: 2026-12-30
- Crate: xila-little-fs, littlefs2-sys
- Review trigger: a new version of LittleFS has a compaction at the mount, or a device that runs for weeks becomes slow before its next start.

## Context

LittleFS stores each directory as a log. Each path search reads the complete log of each directory on the path. LittleFS removes the old entries of a log only when its block of 4,096 bytes is full. On a WT32-SC01 Plus, a start took 6.8 s with a root log of 2,800 bytes, and 3.3 s with the same files and a root log of about 750 bytes.

## Decision

The mount compacts each log that grew by more than 1,024 bytes since its last compaction. The driver does this one time for each mount, before a file is open.

- A compaction writes one commit. The first commit of a log thus tells the length after the last compaction, and the growth is the rest.
- The mount reads all logs already, so the check needs no other read.
- An error in the compaction does not stop the mount. The volume keeps the previous log.

## Alternatives that were rejected

- A maximum length for all logs (`metadata_max` of LittleFS): it splits a directory at half of the maximum, so a directory with 11 entries can take 4 blocks. It also shortens a log only at the next change of that directory. A directory of a full volume that is already longer than the maximum could no longer change.
- `lfs_fs_gc` with a threshold for the complete length: a directory with many entries stays longer than the threshold, so each start erases a block. The function also reads all logs again at each start.
- The inode counter in another file: it changes the format and removes only one source of growth.
- A cache for directories: it needs RAM.

## Impact on the design priorities

- RAM: 4 bytes for each mounted LittleFS.
- Flash memory: the pull request has the numbers.
- CPU time and storage: with a storage image that has a root log of 2,816 bytes, the mean number of read operations of a start decreases from 78,999 to 12,119 (computer test, 200 starts). The first start erases 4 blocks more. After that, one erase follows at least 1,024 bytes of changes in one directory.
- Start time: a WT32-SC01 Plus with a root log of 3,408 bytes reaches the prompt in 2.9 s in place of 3.9 s. The first start with the compaction needs 4.0 s (31 December 2026).
- Security and stability: LittleFS writes the new log to the other block of the pair, and the previous log stays valid until the commit is complete. The tests stop the power at each program and erase operation.
- Maintainability: about 50 lines in the local copy of LittleFS.

## Consequences

- A mount can write to a device with blocks larger than 1,024 bytes, also when the program only reads. This includes a removable card: when the card goes away during the compaction, its previous log stays valid.
- A log can still grow to a full block while a device runs. The next start makes it short.
