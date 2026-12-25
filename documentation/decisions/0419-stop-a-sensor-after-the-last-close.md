# 0419. Stop a sensor after the last close

- Status: Proposed
- Date: 2026-12-25
- Source: Recorded ([Core #1332](https://github.com/xila-project/core/issues/1332))
- Crates: `peripherals`, `drivers_peripherals`
- Related: [0389. Read one sensor quantity at a time](0389-read-one-sensor-quantity.md)
- Review trigger: A driver cannot stop its chip in one attempt and uses too much power until the next opening.

## Context

A chip in a continuous mode converts after the last close of its node and uses
power. A result that was not read stays in the driver, and the next opening can
receive it. A sensor that converts on request has neither problem. The code
that ends a session costs about 340 bytes of flash for each sensor handle type.

## Decision

`Sensor` has the method `stop` and the constant `HAS_STOP`, which is false by
default. With `HAS_STOP`, the node calls `stop` after the last descriptor of
the opening closes and before the next opening starts. A program that ends
without a close drops its files, which closes them.

`stop` returns nothing, tries once and does not wait. A close has no receiver
for an error. A driver that cannot stop its chip discards the results. It
stops the chip at a later call, or `sample` reports the error.

An open that runs at the same time as `stop` on another executor returns
`WouldBlock`, as for each device class with a session end.

## Impact on the design priorities

- Flash memory: a sensor without `stop` adds no code. A sensor with `stop`
  adds about 340 bytes, measured on 2026-12-21 on `thumbv7em-none-eabihf`
  (core#1332), and the code of the driver.
- RAM: no change. Firmware without the feature `sensor` has no change.

## Alternatives that were rejected

- Call `stop` for each sensor. Each driver with an empty `stop` then pays.
- Call `stop` at the next open. The chip converts after the close.
- A timer in each driver. Each driver then needs a timer.
- Return an error from `stop` and try again in the node. The node has no timer,
  so it can only try again at the next open, which the driver can also do.

## Consequences

A driver that implements `stop` without `HAS_STOP` gets no call. A driver that
fails to stop its chip can use power until the next opening.
