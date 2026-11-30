# 0076. Keep internal dependencies on individual Core crates

- Status: Accepted
- Date: 2026-10-27
- Source: Recorded ([Pull request 549](https://github.com/xila-project/core/pull/549))
- Crates: `xila`, `drivers_core`, `drivers_peripherals`
- Review trigger: A Core component cannot depend directly on the owner of an interface.

## Context

The facade collects the public interfaces for callers. Internal services and drivers need explicit dependency edges and narrow feature selection.

## Decision

Keep the public entry points in `xila`. Have Core crates and drivers use the individual Core crates that own the interfaces.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Using the facade inside Core would conceal dependency edges and could create dependency cycles.

## Consequences

The facade can preserve a public path when a library name changes. Internal callers resolve each type from its owner.

## References

- [Issue 547](https://github.com/xila-project/core/issues/547)
- [`core/src/lib.rs`](../../core/src/lib.rs)
- [Pull request 939](https://github.com/xila-project/core/pull/939)
- [0071. Prefix Core library names with xila](0071-d2-prefixed-library-names.md)
