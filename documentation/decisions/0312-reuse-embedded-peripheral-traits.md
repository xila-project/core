# 0312. Reuse embedded peripheral traits

- Status: Accepted
- Date: 2026-11-04
- Source: Recorded ([Core #571](https://github.com/xila-project/core/pull/571))
- Crates: `xila-peripherals`
- Review trigger: Hardware needs a transfer or readiness contract that the standard traits cannot express.

## Context

Core needs portable hardware interfaces and test doubles that the device layer can move between threads.

## Decision

Reuse `embedded-hal` operations for I²C and serial peripheral interface transfers. Use `embedded-io` traits for serial input and output. Keep serial configuration and drain behavior in the Xila contract. Protect shared mock state with the workspace mutex.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. The mutex permits mocks
that implement `Send`, so the device layer can mount them (Core #571,
2026-11-04). Standard traits reduce adapter code and let Core reuse embedded
implementations. The contracts serve the device nodes of Core #385 (serial),
#386 (I²C) and #387 (serial peripheral interface).

## Alternatives that were rejected

Use `RefCell` for mock state. It does not provide the sharing guarantees the device layer needs.

## Consequences

Hardware implementations can reuse standard bus operations. Tests select the mock feature. Asynchronous bus adapters were deferred.

## References

- [Peripheral contracts with Send mocks](https://github.com/xila-project/core/pull/571)
- [Serial device node](https://github.com/xila-project/core/issues/385)
- [I²C device node](https://github.com/xila-project/core/issues/386)
- [SPI device node](https://github.com/xila-project/core/issues/387)
- [Peripheral library](../../libraries/peripherals/src/lib.rs)
- [Driver roles](../../drivers/README.md)
