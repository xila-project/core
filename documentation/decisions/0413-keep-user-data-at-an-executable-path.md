# 0413. Keep user data at an executable path

- Status: Accepted
- Date: 2026-12-25
- Source: Recorded ([Core #1454](https://github.com/xila-project/core/issues/1454))
- Crates: `xila-executable`, `xila-virtual-file-system`
- Review trigger: A system needs to replace a file of a user with a built-in executable.

## Context

`mount_executables!` removed the entry at each path and then mounted the
executable there. A file that root or a package put at the path was lost at the
next start. On a persistent file system, the removal, the new node and the
change of its permissions also wrote to the storage at each start.

A mount leaves a node: an entry of the kind character device with an inode. The
node stays on a persistent file system after a restart.

## Decision

The mount takes over a node that exists. It writes the node only if the inode,
owner, group or permissions change. It keeps the inode of the node if the inode
has a node generation and no other device has it
([0414](0414-give-each-start-its-own-device-inodes.md)).
If the node gets a new inode, the mount gives back the reference of the node to
its previous device, as a removal does
([0404](0404-free-the-entry-of-a-removed-device.md)).

For root, the mount replaces an empty file, which holds no data. It does this
also for a file without attributes, when the size is 0.

Each other entry stays: a file with data or of unknown size, a directory, a link
or a mount point. This includes an entry that another tool wrote without the
attributes of Xila. The mount writes a warning that names the path and continues
with the next executable.

The mount decides under the lock of the virtual file system. It asks only for
the kind and the size, which a file system can give for an entry without
attributes.

## Impact on the design priorities

- RAM: no change.
- Flash memory: the logic is in one function, not in the code of each
  executable.
- Processor time: a start reads the metadata of each path.
- Storage: an unchanged start writes nothing.
- Security and stability: the start does not delete data, and a file at an
  executable path does not stop the start.

## Alternatives that were rejected

- Return an error for a file with data. One file then stops the start of the
  system.
- Remove only the node of an earlier start and create it again. It writes to the
  storage at each start.
- Rename a file of a user to `<name>.kept` and mount. It changes a path that the
  user or a package selected, and the new name can be taken.
- Change `mount_character_device` for all callers. Only a mount that knows that
  its path can have an old node needs this behaviour.

## Consequences

An executable is not available while a file of a user is at its path. The user
moves or removes the file and restarts the system.

`/applications/executables/command_line_shell` is the root shell of a board.
While a file of a user is there, `sudo` cannot start a root shell, and `sudo`
does not run `rm`. The system does not rename or remove the file of the user.
The ways out are:

- `rm` in the login shell, if root can log in: the login shell is in
  `/system/executables`, and the directory belongs to root;
- another LittleFS tool that writes the partition, or a new file system image.

The console transfer session helps only for a login of root, because it has the
permissions of the logged-in user.

A node of a program that the system no longer mounts stays. It has the number of
an earlier start or no number. If the number of this start is different, the
node names no device, and an open of it gives `StaleHandle` (record 0414).

A node does not tell which executable made it. A node of another device at the
path is taken over, as before when the mount removed it.
