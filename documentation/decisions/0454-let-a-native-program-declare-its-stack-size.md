# 0454. Let a native program declare its stack size

- Status: Proposed
- Source: [Core #1578](https://github.com/xila-project/core/issues/1578)
- Date: 2026-12-26
- Crates: xila-native-loader, xila-executable, xila-sys
- Review trigger: The linkers write `-z stack-size` with a `PHDRS` command, or the package installer must refuse a program that needs too much stack.

## Context

Each board gave one stack size to all its loaded native programs: 8 KiB on the Nano 33 BLE and 16 KiB on the Espressif boards. The measurements of [#1227](https://github.com/xila-project/core/issues/1227) show that a small program, which opens, reads and writes a file, uses about 1,660 bytes on `main` (calculated). It uses 1,116 bytes with the correction of [#1571](https://github.com/xila-project/core/pull/1571) (measured on the branch of the experiment). The author of a program knows its need, and the board does not.

## Decision

A program declares the usable bytes of the stack of its main thread in an ELF note `XILA` of type 5, with a descriptor of 4 bytes in the byte order of the image. `XILA_STACK_SIZE(bytes)` of `xila/stack.h` emits it in C, and `xila_sys::stack_size!(bytes)` in Rust. The SDK declares no size itself. The loader refuses a second note, a value of zero and another descriptor size with `InvalidAbiNote`.

The handler of the board selects the stack after it checked the image, and before it makes the process. The rules are the same for a RAM image and for a stored image:

- No note: the program gets the default of the board, as before.
- Below 2,048 bytes (`MIN_STACK_SIZE`): the program gets 2,048 bytes. It never gets less than it declares.
- Above the maximum of the board: the launch fails with `StackTooLarge`, which gives both values. The host never lowers a value.
- The maximum is the default size, unless the board calls `with_maximum_stack_size`. The present boards thus permit smaller stacks only.

The guard of 64 bytes stays below the usable bytes.

A program that is linked into the firmware has no note, because no loader reads it. The firmware gives its size in `LinkedOptions` or `linked_executable!`. `link-archive` refuses an object with the note. In a linked Rust program, `stack_size!` defines the constant `STACK_SIZE` for the firmware. Both forms take a `u32` and refuse zero.

## Alternatives that were rejected

- The program header `PT_GNU_STACK`, which `-z stack-size=N` writes. This is the usual way, but it does not work with the linker scripts of the SDK. LLD 19 and 22 and GNU ld 2.44 ignore the option without a warning if the script has a `PHDRS` command, also with a `PT_GNU_STACK` entry in it. This was measured on 2026-12-26 with the three scripts, for Arm, RISC-V (LLD only) and x86-64. A test of `check_elf.py` repeats it with the present scripts, and fails if a linker starts to write the header. The scripts need the command to put the notes and the tables of an image in a known order. A section without contents can give the header its size. But the check of stored images refuses such a section, because it looks like zero-initialized storage, and each image gets one more program header and section header.
- A field of the package manifest. It does not cover a program that starts without a package.
- An automatic maximum from the free heap. The result of a launch would then depend on the other programs.

## Impact on the design priorities

- RAM: a program that declares 2,048 bytes takes 6,144 bytes less on the Nano 33 BLE and 14,336 bytes less on the Espressif boards (calculated from the stack sizes). Each running RAM image keeps 4 bytes more.
- RAM: the stack is now allocated after the image. The buffer of the file is free at that time, so the largest heap of a start from RAM decreases.
- Flash memory: 24 bytes for each program with the note. The firmware does not grow. The size probe for Cortex-M4F (`thumbv7em-none-eabihf`, `release-embedded`) decreases by 336 bytes with `native-stored-executables` and by 112 bytes with `native-executables`. A part of this is a different selection of inline functions by the compiler, also in code that this change does not touch. The RAM of the probe stays at 224 bytes.
- Processor time: one comparison for each note at the start.
- Security and stability: a native program is trusted code. A value that is too small still causes an overflow, which the guard detects only at a switch of the coroutine.

## Consequences

- The minimum is sufficient for the small program of the context on Cortex-M4F. With an interrupt frame of 104 bytes, about 280 bytes stay free on `main`, and about 830 bytes with #1571. The functions of the interrupt handlers use a part of them. The use of the start alone has no separate measurement. Nothing was measured on Xtensa and RISC-V. On Xtensa each interrupt level needs 256 bytes.
- A failed launch can now occur after the complete image was read. A native program that starts such a program gets `OutOfMemory`.
- A firmware without this change ignores the note and gives its default.
- The installer does not check the size. A package can thus install on a board that refuses to start its program.
- `linked-stack-high-water-mark` also paints the stack of loaded programs and logs their largest use. The text of the log line does not change, because the emulator test of Platforms reads it.
- The size of worker threads does not change: `xila_thread_spawn` takes it as an argument.
