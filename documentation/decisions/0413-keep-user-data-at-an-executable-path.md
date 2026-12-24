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
owner, group or permissions change. It keeps the inode of the node if no other
device has it.

An empty file and an entry without attributes hold no data. A power cut can
leave one, so the executable replaces it.

Each other entry stays: a file with data, a directory, a link or a mount point.
The mount writes a warning that names the path and continues with the next
executable.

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
- Change `mount_character_device` for all callers. Only a mount that knows that
  its path can have an old node needs this behaviour.

## Consequences

An executable is not available while a file of a user is at its path. The user
moves or removes the file and restarts the system.

A node does not tell which executable made it. A node of another device at the
path is taken over, as before when the mount removed it.
