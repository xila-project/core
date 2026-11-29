# 0075. Place Wi-Fi and Ethernet control contracts in the device layer

- Status: Accepted
- Date: 2026-10-17
- Source: Recorded ([Issue 382](https://github.com/xila-project/core/issues/382), applied in [Pull request 979](https://github.com/xila-project/core/pull/979))
- Crates: `device`, `network`, `drivers_core`
- Review trigger: A network device contract cannot be separated from live network state.

## Context

Bluetooth contracts already use the device layer. Network device contracts inside the network subsystem leave an exception that driver authors must know.

## Decision

Place the portable Wi-Fi and Ethernet device contracts in the device layer. Keep the running network stack in the network subsystem.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Documenting the exception would leave driver contracts in two locations.

## Consequences

The approved structure audit records the move. The cited issue documents the layer model. The move itself landed in [pull request 979](https://github.com/xila-project/core/pull/979) (merged 2026-11-29), which measures +8,480 bytes of application size on the WT32-SC01 Plus, of which the moved Wi-Fi code accounts for +32 bytes.

The Wi-Fi control contract is in `device::wifi` (`devices/src/wifi.rs`). It holds the command identifiers (kind byte `b'w'`), the fixed-layout payload types and their validation. The `network` crate does not re-export it. A Wi-Fi driver or a caller imports it from `device`. The wire layout and the command numbers did not change.

`network` keeps the control commands of the network interface (kind byte `b'n'`). Their payloads are the address, route and interface types of the running stack. A driver that reports the interface kind or the link state still depends on `network`.

No Ethernet-specific control command exists. An Ethernet interface uses the generic interface commands of `network`. A future Ethernet-specific contract goes in `device::ethernet`.

## References

- [Issue 405](https://github.com/xila-project/core/issues/405)
- [Pull request 529](https://github.com/xila-project/core/pull/529)
- [Pull request 979](https://github.com/xila-project/core/pull/979)
- [`devices/src/wifi.rs`](../../devices/src/wifi.rs)
- [`subsystems/network/src/device.rs`](../../subsystems/network/src/device.rs)
- [`devices/README.md`](../../devices/README.md)
- [0034. Separate device contracts from hardware traits and adapters](0034-device-layers.md)
