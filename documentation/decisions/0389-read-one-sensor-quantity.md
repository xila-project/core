# 0389. Read one sensor quantity at a time

- Status: Proposed
- Date: 2026-12-18
- Source: Recorded ([Issue 1290](https://github.com/xila-project/core/issues/1290))
- Crates: `device`, `peripherals`, `drivers_peripherals`
- Review trigger: An application needs acceleration and angular velocity from one conversion, or two applications need one sensor at the same time.

## Context

An environmental sensor can measure several quantities. A motion sensor
measures acceleration and angular velocity on three axes. Applications need
the unit, the scale and the sampling limits without access to the bus. An
application that computes a tilt needs the three axes from one conversion.
A conversion can take 750 ms.

## Decision

Use one node for each sensor. Follow [0034](0034-device-layers.md) for the
class layers and [0060](0060-data-only-device-payloads.md) for the control
payloads. Gate the class with `sensor`.

Query or select one quantity at a time. Both commands require only read
access because selection changes only the opening. A reading is a 24-byte
record with three signed 32-bit values, a decimal exponent and the
acquisition time in monotonic microseconds. A motion quantity is one vector
of X, Y and Z from one conversion. A scalar quantity uses the first value.
The node writes zero in the other two, so a driver cannot leak other data.

| Quantity          | Unit                     | Values  | Exponent |
| ----------------- | ------------------------ | ------- | -------- |
| Temperature       | Degree Celsius           | 1       | -3       |
| Relative humidity | Percent                  | 1       | -3       |
| Pressure          | Pascal                   | 1       | -3       |
| Acceleration      | Metre per second squared | X, Y, Z | -6       |
| Angular velocity  | Radian per second        | X, Y, Z | -6       |

The capabilities and each record carry the exponent. Applications use the
exponent of the record. A later quantity can then have another exponent
without a new record layout. New quantities and units do not change the ABI
version. An unknown quantity returns `Unsupported`, the same error as an
absent one. `Quantity` is `#[non_exhaustive]`, so a new quantity does not
break a driver.

A driver returns an error for a measurement outside `i32`. It does not wrap
or saturate the value.

| Measurement                           | Value in the record | Limit of `i32`                   |
| ------------------------------------- | ------------------: | -------------------------------- |
| 110 kPa, exponent -3                  |         110 000 000 | 2147 kPa                         |
| 16 g, 156.9 m/s², exponent -6         |         156 906 400 | 2147 m/s², 219 g                 |
| 2000 degrees per second, exponent -6  |          34 906 585 | 2147 rad/s, 123 000 degrees per second |

One step at exponent -6 is 1 µm/s² or 1 µrad/s. One code of a 16-bit sensor
is 599 µm/s² at 2 g and 133 µrad/s at 250 degrees per second. These figures
come from the full scale and the word size, not from a data sheet.

A read does not wait. A read that has no result starts a conversion if none
runs and returns `WouldBlock`. The next successful read returns the result of
that conversion. The driver reports the end of a conversion through a
readiness callback, as the ADC class does, and `poll` waits for it.
`sample_ready` has no default: a driver that forgot it would report a false
ready state. It returns true when no conversion runs, so that a `poll`
before the first read does not wait forever.

## Impact on the design priorities

On 2026-12-21 a standalone link probe used Rust 1.100.0 on
`thumbv7em-none-eabihf`, size optimization `z`, one code generation unit
and link-time optimization. The probe mounts nodes through the VFS with mock
drivers. The sensor mock has five quantities. The probe used link-only
allocator, clock and critical section stubs. It excluded chip drivers, board
code, heap and stack.

| Nodes in the image | Flash without `sensor` | Flash with `sensor` | Cost of `sensor` |
| ------------------ | ---------------------: | ------------------: | ---------------: |
| DAC                |                  24468 |               27806 |             3338 |
| DAC and ADC        |                  29740 |               32554 |             2814 |

Flash counts `.text`, `.rodata` and `.data`, in bytes. The DAC and ADC image
shows the marginal cost in a firmware that already mounts two classes. With
`sensor` off, both images have the same flash and static RAM as Core at
`2e7f5e0b`. With `sensor` on, static RAM grows from 16 to 20 bytes: the four
bytes belong to the connection flag of the mock. The sensor node object is 64
bytes of heap. The VFS mount entry is extra and was not measured. CPU time
was not measured.

The class has no queue. Each read checks the buffer before one sample attempt
and writes directly into caller storage. No read allocates memory.

## Alternatives that were rejected

- One quantity for each axis. The three axes could come from three
  conversions, so the vector never existed.
- A divisor in thousandths. A rotation of 0.02 degrees per second reads as
  zero, and a `u16` divisor cannot express millionths.
- One node for each axis duplicates node storage and mount entries.
- A queue for each reader needs storage and a producer for a single reading.
- One record for all quantities needs room for unused values or a variable
  length.
- A read that waits for the conversion. `poll` already gives the wait.
- Per-application bus drivers duplicate chip code and require bus permissions.

## Consequences

- A node has one opening. An application that holds a sensor node open gives
  `ResourceBusy` to all other applications, although a sensor is naturally
  shared. This follows the other device classes. Close the node between slow
  samples. A later change can permit more openings without a new ABI.
- Acceleration and angular velocity need two reads and can come from two
  conversions.
- The driver gets no call at the last close, so a continuous conversion does
  not stop. The code that ends a session costs about 340 bytes of flash.
  [Issue 1332](https://github.com/xila-project/core/issues/1332) tracks it.
- [Chip adapters](https://github.com/xila-project/core/issues/1323) and
  [board wiring](https://github.com/xila-project/platforms/issues/612) are
  separate work.
