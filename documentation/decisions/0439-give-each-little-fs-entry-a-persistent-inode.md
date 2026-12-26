# 0439. Give each LittleFS entry a persistent inode

- Status: Accepted
- Source: [Core #1530](https://github.com/xila-project/core/issues/1530)
- Date: 2026-12-26
- Crate: xila-little-fs
- Review trigger: the additional code costs more than about 500 bytes of flash memory, or the metadata write of each group is a measured problem.

## Context

LittleFS reported the inode 0 for each regular file and each directory. A program that compares `st_dev` and `st_ino` took two different files on one mount for the same file. For example, `cp` refused the copy over an existing file.

## Decision

LittleFS gives each new entry a number from a counter that the volume holds, and stores it in the present field of the attributes. The number stays after a write and a rename. The volume does not use a number again.

- The root has the inode 2^32. The other entries get higher numbers. The virtual file system numbers device and pipe nodes from 1, so the two ranges stay apart. A given inode that is not 0 stays.
- The root holds the end of the reserved numbers in its attribute 2, as 8 little-endian bytes.
- The first creation of a mount reserves 64 numbers. Each later group needs one more metadata write. A power cut or a new mount skips the rest of a group.
- An open for writing that creates a file numbers it in its handle, and the close stores the number. An open for reading stores no attributes, so it gives no number. If the reservation fails in this open, the open succeeds and the file keeps the inode 0 without a message, because the file is already open. The virtual file system and the image tool create files before the open.
- A volume without attribute 2 starts at 2^32. Its entries keep the inode 0. One exception: an open for writing with the create flag of an existing file without an inode gives it a number, and the close stores it.

The C library of the SDK needs no change. picolibc 1.8.12 has a 64-bit `ino_t` on each target, and the SDK probe checks directory inodes above 32 bits.

## Alternatives that were rejected

- The first block of the file, or the position of the entry. The value changes when the file or the directory changes.
- A random number. It needs a source of random numbers at each creation and can give one number two times.
- A 32-bit counter. The field and `ino_t` have 64 bits.
- A reservation at each mount. It writes to the storage also when no entry is created.

## Impact on the design priorities

- RAM: 8 bytes for each mounted LittleFS.
- Flash memory: the code of the counter, below the limit of 500 bytes of the default size probe. The pull request has the numbers. A first version with a separate create in the open added 720 bytes.
- CPU time and storage: one metadata write for the first creation of a mount and for each 64 creations. The time to create 1000 files is not measured.

## Consequences

- Images that the same steps make have the same inodes.
- A creation on a volume without free space can fail while it reserves numbers.
