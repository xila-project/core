# Executable launch

Enable `terminal_interrupt` to let a shell call `Launch::with_parent_interrupts`.
The program then receives the terminal interrupts of its parent. The default
is off. A format handler must implement this option for its own tasks.

## Built-in executables

`mount_executables!` mounts each executable at its path. It takes over the node
that an earlier start left there, so an unchanged start writes nothing to the
storage. A file with data, a directory, a link or a mount point at the path
stays. The system then writes a warning and does not mount that executable.
