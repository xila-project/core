# 0065. Expose an optional bounded Bluetooth Low Energy service

- Status: Accepted
- Date: 2026-11-27
- Source: Recorded (maintainer decision of 2026-11-27; [Pull request 901](https://github.com/xila-project/core/pull/901))
- Crates: `bluetooth`, `device`, `drivers_core`
- Review trigger: A supported use case needs more than one active connection.

## Context

Applications need a portable Bluetooth Low Energy interface. The initial device must fit in limited memory and support deterministic tests.

## Decision

Use TrouBLE for the host protocol. Expose typed controls and a bounded event stream through the VFS. Limit the first service to one privileged opening and one connection.

## Impact on the design priorities

- RAM: TrouBLE 0.8.0 with bt-hci 0.10.1 measures 396 bytes of static RAM and 2,736 bytes of async state for the central role on `thumbv7em-none-eabihf` ([issue 406](https://github.com/xila-project/core/issues/406)); on the WT32-SC01 Plus the Bluetooth-enabled image adds 23,612 bytes of static internal SRAM.
- Flash memory: the same probe measures 49,072 bytes of flash for the central role (47,148 bytes for peripheral); the WT32-SC01 Plus image adds 217,728 bytes of linked flash payload with Bluetooth enabled.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A separate protocol implementation would repeat host stack work. Unbounded openings and connections would increase resource use.

## Consequences

A simulated controller can drive the same service as a hardware controller. The first service supports a limited set of Bluetooth roles.

## References

- [Issue 406](https://github.com/xila-project/core/issues/406)
- [`subsystems/bluetooth/README.md`](../../subsystems/bluetooth/README.md)
