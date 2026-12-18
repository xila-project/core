# 0377. Share USB device class registration

- Date: 2026-12-15
- Status: Accepted
- Issue: [Core #390](https://github.com/xila-project/core/issues/390)
- Related: [0034. Separate device contracts from hardware traits and adapters](0034-device-layers.md)

## Context

The ESP32-S3 builds its USB console and human interface device together.
Core needs a way to reuse USB device classes across target controllers and
to report the state of a USB device through the virtual file system.

## Decision

Use the Embassy USB driver trait as the USB device controller contract.
Register classes on the Embassy builder before the controller starts. Each
class supplies its own state and returns its endpoint handles. The board
selects the classes and provides descriptor and endpoint storage.

The status node reports three bits. `ENABLED` means that the controller runs
and a host or bus power is present. A bus reset keeps it. `CONFIGURED` means
that the host selected a configuration. `SUSPENDED` means that the bus is
suspended. A status of zero means that the controller is off or that no host is
present. A status of `ENABLED` alone means that a host is attached and has not
configured the device. This holds only on a controller with VBUS detection. A
controller without it, such as the ESP32-S3 USB OTG controller, sets `ENABLED`
when it starts, and a removed cable shows as `SUSPENDED`.

Class data uses separate interfaces. The `usb-device` feature gates the
contracts and node. USB host support will have a separate controller contract.

## Limits that the driver crate sets

`embassy-usb` 0.7 allows four interfaces and four handlers by default. CDC-ACM
uses two interfaces and one handler. HID and mass storage use one interface and
one handler each. The status handler uses one more handler. CDC-ACM, HID, mass
storage and the status handler therefore use all four interfaces and all four
handlers. A fifth interface, for example a second CDC-ACM class or a custom
class, makes the builder panic at setup. Too many endpoints for the controller
make the endpoint allocation fail at setup in the same way.

The crate that owns the driver must set the limits with the
`max-interface-count-N` and `max-handler-count-N` features of `embassy-usb`, or
with the environment variables of the same names. On the WT32-SC01 Plus, this
crate is `drivers/espressif`. Core cannot set them. Two crates that enable
different values make the `embassy-usb` build script fail. The panic message
names the setting that is too small.

Core cannot turn this into a build-time check. The limits are private to
`embassy-usb`, and the classes call the panicking builder functions. The driver
crate catches the failure on the host instead: build the same device on a fake
controller in a unit test, as the Platforms ESP32-S3 driver does.

## Controllers that cannot use the contract yet

The contract needs `embassy-usb-driver` 0.3. `embassy-nrf` 0.11, the nRF52840
driver, implements the older `embassy-usb-driver` 0.2.2 trait. The
Arduino Nano 33 BLE cannot use the contract until an `embassy-nrf` release moves
to 0.3. This is tracked in the follow-up issue linked from Core #390. The ESP32-S3
driver of esp-hal 1.3 implements 0.3 and can use the contract.

## Impact on the design priorities

- RAM: the board supplies bounded storage. Registration needs no heap allocation.
- Flash memory: the feature is off by default. The stack and node compile out.
- Maintainability: Embassy owns enumeration, the control pipe, and descriptors.

## Alternatives that were rejected

- A common host and device controller contract. The two roles have different
  bus operations and lifecycles.
- A second device bus or descriptor API. This would duplicate the Embassy
  driver contract and require adapters for existing USB device classes.
