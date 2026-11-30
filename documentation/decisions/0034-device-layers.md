# 0034. Separate device contracts from hardware traits and adapters

- Status: Accepted
- Date: 2026-11-09
- Source: Recorded ([Pull request 586](https://github.com/xila-project/core/pull/586))
- Crates: `device`, `file_system`, `peripherals`, `drivers_core`, `drivers_peripherals`
- Review trigger: A device contract needs a dependency on the subsystem that serves it.

## Context

The same device class may have several hardware implementations. Its control command identifiers and payload layouts must stay independent of driver dependencies.

## Decision

Store stable device kinds, commands and payload layouts in `devices/`. Keep hardware-facing traits in libraries and generic VFS adapters in `drivers/`. Keep adapters with an owning subsystem when it manages the device lifecycle. The `devices/` crate depends only on `file_system` and `shared` ([pull request 586](https://github.com/xila-project/core/pull/586), which registered 16 production kind bytes with a uniqueness test).

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Placing commands and adapters in each driver would duplicate the public contract and make command values depend on the target.

## Consequences

A driver implements a hardware trait. A VFS adapter exposes it through the device class contract.

## References

- [Issue 382](https://github.com/xila-project/core/issues/382)
- [Pull request 593](https://github.com/xila-project/core/pull/593)
- [`devices/README.md`](../../devices/README.md)
- [`drivers/README.md`](../../drivers/README.md)
