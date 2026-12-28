# 0468. Keep the line discipline of a terminal in Core

- Status: Accepted
- Date: 2026-12-27
- Issue: [Applications #535](https://github.com/xila-project/applications/issues/535)
- Related: [0396. Bind terminal interrupts to task registrations](0396-bind-terminal-interrupts-to-task-registrations.md)
- Crates: `xila-drivers-core`
- Review trigger: a program needs a terminal with cursor movement in the line editor of the driver.

## Context

The line discipline of a terminal is the code between the raw bytes and a
program. It edits and echoes a line, gives raw input, writes `\n` as `\r\n` and
finds Control+C. Platforms had this code in `drivers/shared`, because only the
serial consoles of the boards used it.

A remote session needs the same behaviour over a network connection. Its
server is an application. Applications must not depend on Platforms, so the
server cannot use the code there.

## Decision

`xila-drivers-core` gets the module `terminal`:

- `TerminalInputDevice` edits and echoes the lines of a raw input device. It
  obeys the terminal attributes (echo, canonical or raw input).
- `TerminalOutputDevice` writes to a raw output device.
- `LineEditor` and `RingBuffer` are the parts without a device.
- `TerminalInterrupt` sends Control+C to the foreground task (decision 0396).

The devices take any two character devices. They do not know if the bytes come
from a serial port or from a network connection. The code comes from Platforms
without a change of behaviour. Platforms then uses the module and removes its
copy. The filter for log messages on a shared console stays in Platforms,
because only a serial console has it.

The Cargo feature `terminal` adds the module. The feature `terminal_interrupt`
adds Control+C and the dependency on the task manager. Both are off by default.

## Impact on the design priorities

- RAM and flash memory: 0 bytes with the features off. A terminal has fixed
  buffers: 256 bytes for the line, 512 bytes for the completed lines and 64
  bytes for the raw input. A board that already has the code from Platforms
  gets the same code from Core.
- CPU time: no change.
- Security and stability: one implementation of the password input without
  echo, with one set of tests.
- Maintainability: one copy for the serial console and the remote session.

## Alternatives that were rejected

- A second copy in Applications. Two copies need each correction twice.
- A dependency of Applications on Platforms. It reverses the dependency
  direction of the project.
- A line editor in each shell. A program that reads a line outside the shell,
  for example a password prompt, needs the same editor.
- A public crate for line editors. Such a crate reads a terminal and gives
  lines to one program. The driver must obey the terminal attributes that each
  program can change, and release a partial line when raw input starts.

## Consequences

- Each new terminal over a byte stream uses these devices.
- `drivers/shared` of Platforms keeps no copy after its next Core lock.
