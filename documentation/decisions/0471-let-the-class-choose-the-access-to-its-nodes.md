# 0471. Let the class choose the access to its nodes

- Status: Accepted
- Date: 2026-12-29
- Source: Recorded ([workspace #21](https://github.com/xila-project/workspace/issues/21))
- Crates: `xila-drivers-peripherals`
- Review trigger: Two nodes of one class need a different group or mode on the same board.

## Context

Each peripheral class had its own function to mount a node. Thirteen of these 15 functions checked a name from the caller, made the directory and mounted the handle. `mount_i2c_device` had another check of the name than the other functions. Decision [0460](0460-check-the-right-in-the-operation.md) asks that a node gets its mode and its group in the same step as its mount.

## Decision

The trait `DeviceClass` gives the directory, the group and the permissions of a class as constants of its handle. Its method `mount` checks the name and mounts the handle, always with the access of the class. `mount_spi_device` and `mount_real_time_clock` stay, because Core selects the names of these nodes. `mount_uart` stays, because a UART has its own device type.

`mount` calls one function that is not generic. A firmware has one copy of it.

## Impact on the design priorities

Measured with the Core size probe ([0344](0344-link-a-core-size-probe.md)) and simulated controllers, on 2026-12-29 with Rust 1.100.0. The first probe mounts six classes, the second one mounts all classes except the USB status node.

| Probe | Cortex-M flash | Xtensa flash |
| --- | ---: | ---: |
| Six classes | -3,528 bytes | -6,236 bytes |
| Fourteen classes | -10,456 bytes | -11,792 bytes |

- RAM: no static variable changes its size.
- Security and stability: `mount` takes no access from the caller. One test checks the owner, the group and the mode of each class. A board can still mount a handle at another path, or with the default access, with the public function `mount_peripheral`.

## Alternatives that were rejected

- A parameter for the access. Each board then repeats the choice, and an omission opens the node to all users.
- The constants in `PeripheralHandle`. The handles that a caller mounts at its own path, such as `PowerHandle`, have no directory.

## Consequences

The caller makes the handle before the mount checks the name. So the constructor of a handle also runs for a wrong name:

- `CanHandle` and `PwmHandle` open their controller, and close it again when the mount fails.
- `UartHandle` calls `set_nonblocking(true)`.
- `AdcHandle`, `CanHandle`, `I2sHandle`, `LedStripHandle` and `SensorHandle` install their readiness callback.
- `I2cHandle` checks its frequency.

When the name and the configuration are both wrong, the caller gets the error of the configuration. An `i2c` node with a wrong frequency does not leave its directory any more.

An `i2c` node accepts each name of one path component, as the other classes do.
