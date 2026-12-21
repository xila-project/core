# 0389. Read one sensor quantity at a time

- Status: Proposed
- Date: 2026-12-21
- Source: Recorded ([Issue 1290](https://github.com/xila-project/core/issues/1290))
- Crates: `device`, `peripherals`, `drivers_peripherals`
- Review trigger: An application needs simultaneous samples from several axes.

## Context

An environmental sensor can measure several quantities. Motion sensors can
report three axes each for acceleration and angular velocity. Applications
need the unit, scale and sampling limits without access to the bus.

## Decision

Use one node per sensor. Follow [0034](0034-device-layers.md) for the class
layers and [0060](0060-data-only-device-payloads.md) for the control payloads.
Gate the class with `sensor`. The lower half supplies the sampling limits
and timestamps each sample at acquisition.

Query or select one quantity at a time. Both commands require only read
access because selection changes only the opening. Duplicate descriptors
share the selection under the existing exclusive opening rule. Each
16-byte record identifies its quantity even if a duplicate changes the
selection between a command and a read.

Use signed 32-bit thousandths of the unit and monotonic microseconds.
Report rates in millihertz so a slow sensor can express less than one
sample per second.

## Impact on the design priorities

On 2026-12-21 a standalone link probe used Rust 1.100.0 on
`thumbv7em-none-eabihf`, size optimization `z`, one code generation unit
and link-time optimization. Each build mounts a DAC node through the VFS.
The last build also mounts a `SensorMock` with nine channels. The probe
used link-only allocator, clock and critical section stubs.

| Build | Flash in bytes | Static RAM in bytes |
| --- | ---: | ---: |
| Core at `2e7f5e0b` | 24468 | 16 |
| This change, `sensor` off | 24468 | 16 |
| This change, `sensor` on | 27304 | 20 |
| Cost of `sensor` | 2836 | 4 |

Flash counts `.text`, `.rodata` and `.data`. Static RAM counts `.data` and
`.bss`. The flash cost includes the mock, its table and `mount_sensor`. It
does not include a chip driver. The sensor node object is 64 bytes of heap
with this mock. The VFS mount entry is extra and was not measured.

The class has no queue. Each read checks the buffer before one sample
attempt and writes directly into caller storage. No read allocates memory
or waits for a conversion. CPU time was not measured.

## Alternatives and consequences

- One node per axis duplicates node storage and mount entries.
- A queue per reader needs storage and a producer even for a single reading.
- A record for every axis together can preserve simultaneous acquisition.
  It also requires room for unused values or variable record lengths.
  Separate reads can have different timestamps.
- A read that waits for a conversion needs each driver to report that the
  sample is ready. A read returns `WouldBlock` instead. Revisit this with the
  first chip driver that has a long conversion time.
- Per-application bus drivers duplicate chip code and require bus permissions.
  [Chip adapters](https://github.com/xila-project/core/issues/1323) and
  [board wiring](https://github.com/xila-project/platforms/issues/612)
  remain separate work.
