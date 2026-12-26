# Log

Xila's log subsystem. Code logs through the `log` crate's front end. One
`LoggerTrait`, the console, receives the messages. See the crate documentation
for the levels and the message style.

## Features

| Feature | Adds |
| --- | --- |
| `ring_buffer` | A ring of recent lines in RAM, run-time levels for the console and the ring, and the log lines of the crash report. |

The `log_ring_buffer` feature of the `xila` crate enables `ring_buffer`. A board
installs the ring and chooses its size:

```rust,ignore
static RING: log::ring::RingBuffer<2048> = log::ring::RingBuffer::new();
log::ring::install(&RING, monotonic_time);
```

The `log_device` feature of `xila-drivers-core` gives the `/devices/log` node:

```rust,ignore
drivers_core::log::mount(&virtual_file_system, task).await?;
```

The `services_log` feature of the `xila` crate enables `log_ring_buffer` and
`log_device`. With `services`, it also adds the write side of this node, which the
supervisor of the packaged services uses for their output.

Decision record
[0380](../../documentation/decisions/0380-keep-recent-log-lines-in-a-text-ring.md)
gives the design and its cost.
