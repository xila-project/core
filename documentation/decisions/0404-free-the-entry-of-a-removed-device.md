# 0404. Free the entry of a removed device node

- Status: Accepted
- Date: 2026-12-24
- Source: [Core #1403](https://github.com/xila-project/core/issues/1403)
- Crates: `virtual_file_system`
- Review trigger: A device node can have more than one name, or device nodes stay on a persistent file system.

## Context

The virtual file system keeps a table of character devices and a table of block devices. The inode of a device node selects its entry. The entry stayed after the node was removed. A program that mounts and removes a device many times used more memory each time.

## Decision

The reference count of an entry counts the node and each open file. A removal, an unmount, a rename or a mount that replaces the node gives back the reference of the node. The table drops the entry when the count reaches zero. The inode is then free for the next device.

The node gives back its reference only if its file system does not store inodes (`FileSystemOperations::persistent_attributes`). A stored node can be from an earlier start and have the inode of another device. So:

| The node is on | Removal, unmount, rename or mount over the node |
|---|---|
| A file system that does not store inodes, for example the memory file system on `/devices` | The entry goes with the last open file |
| A file system that stores inodes, for example LittleFS | The table keeps the entry until the system stops |

An open file on a removed node keeps its entry. A new device cannot take the same inode, so the file cannot reach the new device.

A block device entry also records that its node is gone, with the `storage-format` feature. The format operation must count an open file on such an entry.

## Impact on the design priorities

- RAM: an entry has 24 bytes on a 32-bit target (type size). The new flag uses padding. The table no longer grows with each mount and removal. It keeps the capacity for the largest number of devices at one time.
- Flash memory: the sum of the code and constant sections of the `virtual_file_system` library for `thumbv7em-none-eabihf` changes from 84116 to 83306 bytes with one code generation unit (2026-12-24, Rust 1.100.0, default features). This is not a linked image.
- CPU time: a rename reads the attributes of its destination once more. Not measured.
- Security and stability: the removal of a node cannot release a device of another node. A new device cannot take the inode of an entry with an open file.

## Alternatives that were rejected

Use a free entry again and keep the entries. The table needs the same information to know that an entry is free: the node is gone and no file is open. It then saves no flash memory and keeps dead entries.

## Consequences

- The driver object of a removed device stays in memory, because a mount takes a `'static` reference.
- The table keeps the entry of a device whose node is on a persistent file system. The inode of such a node can be from an earlier start.
- A node from an earlier start still has the inode of another device. An open of this node reaches that device. An unmount of this node calls the unmount function of that device. This decision does not change that.

## References

- [`subsystems/virtual_file_system/src/file_system/handles.rs`](../../subsystems/virtual_file_system/src/file_system/handles.rs)
- [0055. Track open device references by mount identity](0055-device-mount-identity.md)
