# Executable launch

Enable `terminal_interrupt` to let a shell call `Launch::with_parent_interrupts`.
The program then receives the terminal interrupts of its parent. The default
is off. A format handler must implement this option for its own tasks.

## Built-in executables

`mount_executables!` mounts each executable at its path. It takes over the node
that an earlier start left there, so an unchanged start writes nothing to the
storage. For root, it replaces an empty file. A file with data, a directory, a
link or a mount point at the path stays. The system then writes a warning and
does not mount that executable. Record
[0413](../../documentation/decisions/0413-keep-user-data-at-an-executable-path.md)
states how to remove such an entry at the path of the root shell.

Every user can start these executables. To limit this, call
`mount_executable_with_access` with a group and permissions, for example the
group `sudo` and mode `0750`.
