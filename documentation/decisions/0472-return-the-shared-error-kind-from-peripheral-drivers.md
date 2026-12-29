# 0472. Return the shared error kind from peripheral drivers

- Status: Accepted
- Date: 2026-12-29
- Source: Recorded ([workspace #21](https://github.com/xila-project/workspace/issues/21))
- Crates: `xila-peripherals`, `xila-drivers-peripherals`, `time`
- Review trigger: A caller of a driver needs an error detail that `Kind` does not have.

## Context

Nine driver contracts had their own error type: `adc`, `dac`, `human_interface`, `i2s`, `led_strip`, `one_wire`, `power`, `real_time_clock` and `sensor`. Each node changed that type to `io_error::Kind` with its own function. Only the `adc` node used the difference: a busy reservation is `ResourceBusy`, a busy conversion is `WouldBlock`, and an empty queue ends a batch without a failure. A busy driver is `WouldBlock` in some classes and `ResourceBusy` in other classes.

## Decision

The nine contracts return `io_error::Kind`, as decision [0072](0072-d3-canonical-error-types.md) asks. The node returns the kind without a change, except a busy reservation of an `adc` channel, which stays `ResourceBusy`. A class in which a driver can be busy has a constant `BUSY` with its kind:

| Class | `BUSY` |
| --- | --- |
| `adc`, `human_interface`, `led_strip`, `sensor` | `WouldBlock` |
| `i2s`, `real_time_clock` | `ResourceBusy` |

`can`, `i2c`, `pwm`, `spi` and `uart` keep their error types, because these types implement the error traits of `embedded-hal`, `embedded-can` or `embedded-io`. The language does not permit this crate to implement them for `Kind`.

A driver returns these kinds for the errors of the earlier types:

| Class | Earlier error | Kind |
| --- | --- | --- |
| `adc` | `InvalidChannel` | `InvalidArgument` |
| `adc` | `Busy` | `WouldBlock` (`BUSY`) |
| `adc` | `Unsupported` | `Unsupported` |
| `dac` | `InvalidValue` | `InvalidArgument` |
| `dac` | `Unsupported` | `Unsupported` |
| `human_interface` | `NotConnected` | `NotConnected` |
| `human_interface` | `Busy` | `WouldBlock` (`BUSY`) |
| `i2s` | `InvalidArgument` | `InvalidArgument` |
| `i2s` | `Unsupported` | `Unsupported` |
| `i2s` | `Busy` | `ResourceBusy` (`BUSY`) |
| `i2s` | `NotStarted` | `InvalidState` |
| `i2s` | `OutOfMemory` | `OutOfMemory` |
| `led_strip` | `InvalidLength` | `InvalidArgument` |
| `led_strip` | `Busy` | `WouldBlock` (`BUSY`) |
| `led_strip` | `Unsupported` | `Unsupported` |
| `one_wire` | `Bus` | `InputOutput` |
| `one_wire` | `Timeout` | `TimedOut` |
| `one_wire` | `NoPresence` | `NotConnected` |
| `one_wire` | `InvalidRom` | `InvalidArgument` |
| `one_wire` | `CrcMismatch` | `CorruptData` |
| `one_wire` | `UnexpectedResponse` | `ProtocolError` |
| `power` | `Unsupported` | `Unsupported` |
| `real_time_clock` | `Invalid` | `InvalidArgument` |
| `real_time_clock` | `Busy` | `ResourceBusy` (`BUSY`) |
| `sensor` | `Busy` | `WouldBlock` (`BUSY`) |
| `sensor` | `Disconnected` | `DeviceUnavailable` |
| All except `one_wire` | `Other` | `InputOutput` |

## Impact on the design priorities

Measured as in decision [0471](0471-let-the-class-choose-the-access-to-its-nodes.md), on 2026-12-29 with Rust 1.100.0.

| Probe | Cortex-M flash | Xtensa flash |
| --- | ---: | ---: |
| Six classes | -112 bytes | -84 bytes |
| Fourteen classes | -364 bytes | -560 bytes |

- RAM: no static variable changes its size. A kind uses two bytes, an old error type one byte.
- Security and stability: a program gets the same kind as before for each error. One test checks the `BUSY` constants and that the nodes return the kind of the driver.

## Alternatives that were rejected

- One kind for a busy driver in all classes. It changes what a program sees.
- `From<Error> for Kind` for each class. The nine types and their conversions stay.

## Consequences

A driver must use the `BUSY` constant of its class. `Kind::WouldBlock` from an `i2s` driver gives a program another error than before. The texts of the nine types are gone: a log shows the text of the kind.
