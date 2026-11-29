# 0074. Name device crates for their layer roles

- Status: Accepted
- Date: 2026-11-09
- Source: Recorded ([Pull request 586](https://github.com/xila-project/core/pull/586))
- Crates: `device`, `peripherals`, `drivers_peripherals`, `drivers_core`
- Review trigger: A new device role no longer fits the four crate boundaries.

## Context

The contract crate, hardware traits, VFS adapters and portable drivers have separate responsibilities. The names should show those responsibilities.

## Decision

Keep the four roles. Rename the device-layer crates by role with the Core library rename. Use the documented layer boundaries to place their contents.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Keeping only a prose description would still require a caller to look up the role of an ambiguous crate.

## Consequences

The approved structure audit groups these renames with the library rename. The cited pull request establishes the boundaries. Current manifests retain their existing names.

## References

- [Issue 382](https://github.com/xila-project/core/issues/382)
- [`devices/README.md`](../../devices/README.md)
- [`drivers/README.md`](../../drivers/README.md)
- [0071. Prefix Core library names with xila](0071-d2-prefixed-library-names.md)
