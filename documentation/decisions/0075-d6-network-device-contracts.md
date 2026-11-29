# 0075. Place Wi-Fi and Ethernet control contracts in the device layer

- Status: Accepted
- Date: 2026-10-17
- Source: Recorded ([Issue 382](https://github.com/xila-project/core/issues/382))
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

The approved structure audit records the move. The current code still keeps these contracts in `network`. The cited issue documents the layer model.

## References

- [`subsystems/network/src/device.rs`](../../subsystems/network/src/device.rs)
- [`devices/README.md`](../../devices/README.md)
- [0034. Separate device contracts from hardware traits and adapters](0034-device-layers.md)
