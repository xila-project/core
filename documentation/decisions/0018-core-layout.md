# 0018. Classify Core crates by runtime ownership

- Status: Accepted
- Date: 2026-10-17
- Source: Recorded ([Issue 408](https://github.com/xila-project/core/issues/408))
- Crates: all
- Review trigger: A new crate cannot be classified by runtime ownership.

## Context

The `modules/` directory grouped runtime services with reusable code. Both groups contained Rust crates. [Issue 408](https://github.com/xila-project/core/issues/408) records the classification rule: a subsystem owns or coordinates a runtime capability that the system assembles; a library provides reusable contracts or implementations; holding internal state alone does not make a crate a subsystem. The dependency direction is libraries <- subsystems, and drivers implement the generic Xila contracts.

## Decision

Place runtime-owned services in `subsystems/` and reusable contracts and implementations in `libraries/`. Keep drivers in `drivers/`. Classify a crate by its role in runtime assembly.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A rule based only on whether a type has mutable state would classify reusable stateful libraries as runtime services.

## Consequences

A service owns or coordinates its runtime lifecycle. A library can hold state without owning a runtime service. [Pull request 457](https://github.com/xila-project/core/pull/457) (2026-10-19) moved 379 files from `modules/` into `subsystems/` and `libraries/` without changing package names or public APIs.

## References

- [Pull request 457](https://github.com/xila-project/core/pull/457)
- [`subsystems/README.md`](../../subsystems/README.md)
- [`libraries/README.md`](../../libraries/README.md)
- [`drivers/README.md`](../../drivers/README.md)
