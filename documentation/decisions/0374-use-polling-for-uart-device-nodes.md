# 0374. Use polling for UART device nodes

- Status: Accepted
- Date: 2026-12-15
- Source: [Issue 1179](https://github.com/xila-project/core/issues/1179)
- Review trigger: UART nodes support more than one opening.

## Decision

Use the [VFS polling contract](0019-polling-input-output.md). A blocking write can return a short count. Drain has no timeout. It waits for the transmit queue and hardware FIFO to empty and the last stop bit to leave the transmitter. After discard it waits for the transmitter to stop.

Allow one receive wait and one transmit wait per UART. A blocking call in an occupied direction returns `ResourceBusy`. A non-blocking probe returns `WouldBlock`. The VFS cancels registrations after completion or when it drops an operation.

Short lock contention wakes the blocking caller for a retry with its existing task waker. This adds no lock-wait storage.

Espressif returns an error for transmit discard. If flow control holds output indefinitely, cancel the pending drain by dropping the future. [Platforms issue 532](https://github.com/xila-project/platforms/issues/532) tracks transmit discard.

## Impact

Each opening or duplicate stores one byte of UART state in its context allocation. The node counts the descriptors that share its opening in one `usize`. Waiting adds no allocation per operation. The Nano 33 BLE build measures the linked cost of the Core and Nordic adapter in [Platforms pull request 530](https://github.com/xila-project/platforms/pull/530).

## Alternatives that were rejected

- A node wait queue duplicates the waker storage in the driver.
- Blocking in the driver stalls the executor while the hardware waits.
- A critical section around an endpoint call saves lock bookkeeping but masks interrupts during FIFO copies and configuration.
