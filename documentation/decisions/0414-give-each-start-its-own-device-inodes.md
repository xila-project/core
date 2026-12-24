# 0414. Give each start its own device inodes

- Status: Accepted
- Date: 2026-12-25
- Source: Recorded ([Core #1466](https://github.com/xila-project/core/issues/1466))
- Crates: `virtual_file_system`
- Related: [0044. Mount device nodes on a memory file system](0044-volatile-device-mount.md),
  [0404. Free the entry of a removed device node](0404-free-the-entry-of-a-removed-device.md),
  [0413. Keep user data at an executable path](0413-keep-user-data-at-an-executable-path.md)
- Review trigger: A platform cannot give a different number at each start, or a
  node must keep its device across a restart without a new mount.

## Context

A device node or a named pipe node holds an inode. The device and pipe tables
are empty at each start and gave the numbers from 1 again. A node on a
persistent file system stays after a restart, so it could name a device or a
pipe of this start. The removal of an old pipe node removed a new pipe. An open
of an old device node opened another device.

## Decision

The upper 32 bits of each new device and pipe inode are the node generation.
`initialize`, `initialize_with_options`, `VirtualFileSystem::new` and
`VirtualFileSystem::new_with_options` take it as a required argument. 0 becomes
1, because an inode with the upper half 0 comes from a system without this
number.

The number must be different at each start. It does not have to be secret, so a
pseudorandom number is enough. With a constant, the removal of an old node, or a
mount over it, can free the entry of a device of this start.

A mount over a node keeps the inode of the node only if its upper half is not 0
and no other device has it. A system without this number gave one low inode to
different nodes at different starts.

## Impact on the design priorities

- RAM: 4 bytes. The structure grows from 176 to 180 bytes on
  `thumbv7em-none-eabihf`. A device or pipe entry keeps its size, because an
  inode has 64 bits.
- Flash memory: the sum of the code and constant sections of the
  `virtual_file_system` library for `thumbv7em-none-eabihf` changes from 81530
  to 81460 bytes with one code generation unit (2026-12-25, Rust 1.100.0,
  default features). The library does not hold the generic constructors. This is
  not a linked image.
- Processor time: no change at an access.
- Storage: no new format. A node without a node generation that a mount takes
  over is written one time.
- Security and stability: a node of an earlier start can have the number of this
  start. The probability is about N in 2^32 for each start, where N is the
  number of earlier numbers on the nodes of the storage. Such a node can name a
  device or a pipe, and its removal frees that entry. With a constant, this can
  occur at each start.

## Alternatives

| Design | Flash writes | RAM | Judgment |
|---|---|---|---|
| Required argument | None | 4 bytes | Selected. The compiler finds each board that does not pass a number |
| A method that sets the number after the constructor | None | 4 bytes | Rejected. A board that does not call it keeps the defect, and nothing shows it |
| A counter in the root file system, at each start | 1 metadata commit at each start | 4 bytes | Rejected. An unchanged start must not write |
| A counter, only when a start creates a persistent node | 1 commit on such a start | 4 bytes and a flag | Second choice. It needs a stored field and code in the mount path. Each file system that stores inodes needs its own counter, or a card with nodes from another system collides |
| No inode in the node, the path in the table | None | The path of each device | Rejected. A rename of a parent directory must change the paths. An open through a directory handle has no full path |
| Remove old nodes at start | 1 commit for each old node | None | Rejected. It scans all directories at each start |
| Read `/devices/random/source` in the first persistent mount | None | 4 bytes | Rejected. The platforms do not change, but the random device must be mounted first and nothing shows this order |
| The clock | None | 4 bytes | Rejected. `Time` has a resolution of one second, and a board without a battery clock repeats its values |

## Consequences

- Each caller passes the number. Tests pass 1.
- Each platform reads the number from a random or pseudorandom source before it
  creates the virtual file system
  ([Platforms #735](https://github.com/xila-project/platforms/issues/735)).
- A board that has no number that changes passes a constant and says so in a
  comment. It is worse than before this record: record 0404 alone kept the entry
  of a node on LittleFS, and now the removal of an old node can free the entry of
  a live device.
- A platform must not continue without a message when the read of its source
  fails.
- An unmount of a device node of an earlier start gives `StaleHandle`. A removal
  deletes the node.
