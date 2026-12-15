# 0373. Use polling for UART device nodes

- Status: Accepted
- Date: 2026-12-15
- Source: [Issue 1179](https://github.com/xila-project/core/issues/1179)
- Crates: `device`, `drivers_peripherals`, `peripherals`, `virtual_file_system`
- Review trigger: UART nodes support more than one opening.

## Decision

Use the VFS polling contract for UART reads, writes and the `DRAIN` command.
A non-blocking descriptor probes once and returns `WouldBlock` if it would
have to wait. `DRAIN` completes when the transmitter sends the last queued
byte. File flush has no effect on a UART. `FLUSH_TX` discards queued output.

A UART node has one exclusive opening. Duplicated descriptors can have one
pending receive and one pending transmit operation between them. Returning
`ResourceBusy` for a second operation in the same direction prevents that
operation from replacing the first operation's waker. The VFS cancels
registrations on completion or when it drops an operation.

## Impact

The node reserves two wait directions without allocating per operation.
The opening context stores its reservations. The UART driver uses the device
interrupts to wake waiting operations.

## References

- [0019. Use one polling contract for device input and output](0019-polling-input-output.md)
