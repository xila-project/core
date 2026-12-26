# 0430. Identify the mount of an entry in the file statistics

- Status: Accepted
- Date: 2026-12-25
- Source: [Core #1178](https://github.com/xila-project/core/issues/1178)
- Crates: `file_system`, `virtual_file_system`, `xila-abi-application`
- Review trigger: A device needs more than 255 mounts, or a mount can move.

## Context

Two mounts can use the same inode numbers. `Statistics` did not identify the mount, and the C library did not set `st_dev`. A program could thus not see that two paths name files on two mounts.

## Decision

The virtual file system gives each file system an identifier from 1 to 255 when it mounts it. The root has 1. The identifier is the smallest one that no mount and no open handle uses. `Statistics::mount` carries it, and 0 is the value of an entry on no mount, such as an unnamed pipe. The native interface has it in `XilaStatistics::mount`, in place of a reserved field. The C library copies it to `st_dev`.

The file system backends do not know the identifier. The virtual file system adds it to the statistics, and each open file and directory keeps a copy.

## Impact on the design priorities

- RAM: the identifier uses a byte of padding in `Statistics`, which stays at 64 bytes. On a 32-bit target, `File` stays at 88 bytes and `Directory` at 24 bytes, so the futures do not grow for this field. The static RAM does not change.
- Flash memory: 176 bytes, measured on 2026-12-25 with the size probe on Core `806e082c`, for `thumbv7em-none-eabihf` with Rust 1.100.0. The default build grows from 188636 to 188812 bytes. The build with native programs grows by 144 bytes, from 265048 to 265192 bytes.
- CPU time: a mount compares the identifiers of the present file systems. Statistics copy one byte.

## Alternatives that were rejected

- A hash of the mount path. Two paths can have the same hash, and the value changes if a mount moves.
- The index in the mount table. A format operation removes entries, so the index of a mount can change.
- A counter that never gives a value two times. A device that mounts a memory card many times uses all the values of a byte, and a larger type does not fit in the padding.
- An attribute of the backend. Each backend would store a value that only the virtual file system knows.

## Consequences

- A program must not keep an identifier after an unmount, because a later mount can get the same value.
- A mount fails with `NoSpace` if all 255 identifiers are in use.
- Equal identifiers and equal inodes do not prove that two entries are the same. LittleFS stored the inode 0 for files and directories until [0439](0439-give-each-little-fs-entry-a-persistent-inode.md).

## References

- [0026. Protect mount points from namespace changes](0026-mount-namespace.md)
- [0055. Track open device references by mount identity](0055-device-mount-identity.md)
