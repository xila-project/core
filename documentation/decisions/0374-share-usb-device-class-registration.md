# 0374. Share USB device class registration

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

The status node reports configuration and suspend state. Class data uses
separate interfaces. The `usb-device` feature gates the contracts and node.
USB host support will have a separate controller contract.

## Impact on the design priorities

- RAM: the board supplies bounded storage. Registration needs no heap allocation.
- Flash memory: the feature is off by default. The stack and node compile out.
- Maintainability: Embassy owns enumeration, the control pipe, and descriptors.

## Alternatives that were rejected

- A common host and device controller contract. The two roles have different
  bus operations and lifecycles.
- A second device bus or descriptor API. This would duplicate the Embassy
  driver contract and require adapters for existing USB device classes.
