# 0379. Read GPIO edge events from the line node

- Status: Accepted
- Date: 2026-12-18
- Source: [Issue 384](https://github.com/xila-project/core/issues/384)
- Crates: `device`, `peripherals`, `drivers_peripherals`
- Review trigger: A chip node serves multiple lines, or a program needs the
  time of an edge or the number of edges.

## Context

A program could only poll the level of a GPIO line. A button or a sensor
interrupt line needs a wait that costs no processor time.

## Decision

`CONFIGURE` selects the edges of an input line in one byte that was reserved.
On such a line, `read` waits for an edge and returns one byte: the level that
the edge led to. `poll` reports the line readable when an edge is pending.
`GET_LEVEL` returns the level without waiting.

The lower half implements `peripherals::gpio::EdgeInput`: `listen` and
`poll_edge` with a task context. It latches edges and keeps one waker.

The node always gives the lower half a waker that notifies the readiness hub.
Each descriptor with a waiting `read` has its own registration in the hub, and
`cancel_operation` removes it. Each `poll` has its own registration too. One
edge therefore wakes all waiters, and no waiter can replace the registration of
another. The UART
node ([pull request 1262](https://github.com/xila-project/core/pull/1262)) gives
the task waker to the driver and allows one waiter for each direction. It does
not change the readiness that `poll` reports, so it has no second waiter.

The `gpio-events` Cargo feature gates the trait, the node code and `GET_LEVEL`.

## Limitations

- No queue exists. Edges before a `read` give one event with the direction of
  the newest edge.
- An event has no timestamp. A time taken at `read` is not the time of the edge,
  and esp-hal gives no time for an edge.
- Each edge wakes every waiter of the readiness hub, which checks its own
  sources again. A signal with a high edge rate costs processor time. On the
  boards, esp-hal disables the pin interrupt after an edge until the node waits
  again. The reader therefore limits the interrupt rate, and a fast signal
  cannot occupy the processor with interrupts.
- A lower half that calls the waker from an interrupt handler runs
  `notify_readiness` there, as the CAN adapter does.

## Impact on the design priorities

- RAM: each descriptor of a peripheral node allocates one pointer. A waiting
  `read` allocates its registration and one entry in the hub.
- Flash memory: without `gpio-events`, the node has no edge code.

## Alternatives that were rejected

- A structured event with a line offset, a timestamp and a sequence number, as
  [issue 384](https://github.com/xila-project/core/issues/384) proposed. A line
  node has one line, and the latch gives no time and no count.
- An event queue in the node. It costs RAM for each line and needs an interrupt
  handler in every lower half that knows the queue.
- A separate event device. The line node already owns the line.
- An asynchronous method that returns a future (`embedded_hal_async::digital::Wait`).
  The node would have to store a future that borrows the line that it owns.
