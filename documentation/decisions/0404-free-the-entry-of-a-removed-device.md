# 0404. Free the entry of a removed device node

- Status: Accepted
- Date: 2026-12-24
- Source: [Core #1403](https://github.com/xila-project/core/issues/1403)
- Crates: `virtual_file_system`
- Review trigger: A device node can have more than one name.

## Context

The virtual file system keeps a table of character devices and a table of block devices. The inode of a device node selects its entry. The entry stayed after the node was removed. A program that mounts and removes a device many times used more memory each time.

## Decision

The reference count of an entry counts the node and each open file. A removal, an unmount, a rename or a mount that replaces the node gives back the reference of the node. The table drops the entry when the count reaches zero. The inode is then free for the next device.

This is the same on each file system. A node of an earlier start stays on a persistent file system, but it has no entry, because each start has its own node generation ([0414](0414-give-each-start-its-own-device-inodes.md)). Only this number protects a live device from the removal of an old node. If two starts have the same number, that removal can free the entry of a live device.

An open file on a removed node keeps its entry. A new device cannot take the same inode, so the file cannot reach the new device.

A block device entry also records that its node is gone, with the `storage-format` feature. The format operation must count an open file on such an entry.

## Impact on the design priorities

- RAM: an entry has 24 bytes on a 32-bit target (type size). The new flag uses padding. The table no longer grows with each mount and removal. It keeps the capacity for the largest number of devices at one time.
- Flash memory: the sum of the code and constant sections of the `virtual_file_system` library for `thumbv7em-none-eabihf` changes from 84116 to 83306 bytes with one code generation unit (2026-12-24, Rust 1.100.0, default features). This is not a linked image.
- CPU time: a rename reads the attributes of its destination once more. Not measured.
- Security and stability: the removal of a node of this start cannot release a device of another node. For a node of an earlier start, only the node generation protects a live device (record 0414). A new device cannot take the inode of an entry with an open file.

## Alternatives that were rejected

Use a free entry again and keep the entries. The table needs the same information to know that an entry is free: the node is gone and no file is open. It then saves no flash memory and keeps dead entries.

## Consequences

- The driver object of a removed device stays in memory, because a mount takes a `'static` reference.
- A node of an earlier start has no entry. An open or an unmount of it gives `StaleHandle`, and its removal changes no table. Record 0414 gives the limits.

## References

- [`subsystems/virtual_file_system/src/file_system/handles.rs`](../../subsystems/virtual_file_system/src/file_system/handles.rs)
- [0055. Track open device references by mount identity](0055-device-mount-identity.md)
