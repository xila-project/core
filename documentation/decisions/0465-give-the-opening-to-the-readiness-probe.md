# 0465. Give the opening to the readiness probe

- Status: Proposed
- Date: 2026-12-27
- Source: Recorded ([Core #1644](https://github.com/xila-project/core/issues/1644))
- Crates: `xila-file-system`, `xila-virtual-file-system`, `xila-network`
- Amends: [0399](0399-add-a-tcp-client-device.md)
- Review trigger: a device needs a waker of the task in its probe, or a probe must read private data of the opening.

## Context

`CharacterDevice::readiness` received the requested events only. The TCP client
and the MQTT client keep one connection for each opening, so they could not
answer for the node. A poll reported them as ready at once, and a program had to
try and sleep in a loop.

A probe does not use the open file. Another task can read the file during the
poll, or close it, and the probe must not keep a connection or the end of a
pipe. The context of an opening is one owned value, which `read` and `write`
change. A probe thus cannot refer to it.

## Decision

1. `readiness` receives a `Context`. `Context` can hold shared data in place of
   private data. `Context::new_shared` makes it, and `Context::share` gives the
   same data to another context. The probe of a file holds such a context. For
   private data, the context of the probe is empty.
2. The openings of a device are counted by the device, not by the number of
   contexts. A probe does not keep a connection. After the close, its device
   reports the end.
3. The TCP and the MQTT client keep their state as shared data and have a probe.
   A direction is ready when an operation returns at once, also with an error or
   with the end of the stream. The end of an MQTT session thus does not depend on
   a turn of the session task: a reader that finds an empty queue in a finished
   session takes the last event from the shared state. `read` and the probe each
   look at the queue and the state in one critical section.
4. No new task or timer exists. The runner of the network stack already notifies
   the readiness hub after a poll that changed a socket, where the stack also
   wakes the sockets. The connection task of the TCP client notifies the hub at
   the end of the attempt. The session task of the MQTT client notifies it after
   it queued an event, took a command or ended.
5. The network stack library reports no change when it ends a connection without
   a packet: the time limit expired and the link is down, or the interface lost
   the address of the connection. The stack thus also compares the number of
   active connections before and after each poll.
6. A probe that finds the stack locked reports no event and notifies the hub, so
   that each waiter tries again.

## Impact on the design priorities

- Flash memory: 136 bytes less in the default build (187,944 to 187,808), 560 bytes
  more with `tcp_client_device` (200,360 to 200,920) and 8 bytes more with `mqtt`
  (227,080 to 227,088). The shorter `read` of the MQTT client saves 592 bytes. The
  comparison of the active connections (point 5) costs 88, 464 and 504 bytes in
  these builds, measured before the change of this `read`. Measured on 27 December 2026 with the size
  probe for `thumbv7em-none-eabihf`, against the commit before this change.
- RAM: static RAM does not change (168 bytes). A `Context` grows by one tag,
  from 8 to 12 bytes on a 32-bit target. With the alignment, each open file uses
  8 bytes more (`SynchronousFile`, 88 to 96). The probe `FileReadiness` grows from
  16 to 24 bytes. A file of the native interface contains both and uses 16 bytes
  more (104 to 120). Measured with `size_of` for `thumbv7em-none-eabihf`. An
  opening of the TCP or the MQTT client keeps one allocation, before two. Its
  creation needs two for a short time, because the state moves from a box to the
  shared allocation.
- Processor time: a program that waits for a connection does not poll. Each
  change of any socket wakes all the waiters of the hub, as before.
- Security and stability: a probe can run after the close. It then reads only
  the shared state, which has no socket.

## Alternatives that were rejected

- A second function with the context. It gives two functions for one question and
  one more entry in each device table.
- A reference to the open file in the poll. The file can be closed during the
  poll, and a read holds an exclusive reference to it.
- A copy of the context with `clone_context`. It counts as an opening, so a poll
  keeps the connection after the close.
- Shared data for each device. Most devices change their data and need an owner.

## Consequences

- Each implementation of `CharacterDevice::readiness` receives one more parameter.
  `DirectCharacterDevice::readiness` does not change, because a direct device keeps
  no data for each opening.
- A connection that the server reset reports `HANGUP` and both directions, but
  not `ERROR`. The next read returns the error.
- The poll of a native TCP socket uses the same hub, so it now also ends when a
  connection ends without a packet.
