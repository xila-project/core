# Executable launch

Enable `terminal_interrupt` to let a shell call `Launch::with_parent_interrupts`.
The program then receives the terminal interrupts of its parent. The default
is off. A format handler must implement this option for its own tasks.
