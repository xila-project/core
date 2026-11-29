# 0031. Keep the public xila facade in a dedicated crate

- Status: Accepted
- Date: 2026-10-27
- Source: Recorded ([Pull request 549](https://github.com/xila-project/core/pull/549))
- Crates: `xila`
- Review trigger: The facade cannot expose a required feature without creating a cycle.

## Context

The root package mixed the public API with workspace configuration. Unconditional imports also broke the build without default features.

## Decision

Use a virtual Cargo workspace. Put the public `xila` facade in `core/` and keep it as the default member. Forward features through its manifest.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Keeping the facade at the root mixed package and workspace duties.

## Consequences

The facade gives callers one entry point. Internal crates keep their own dependencies and APIs.

## References

- [Issue 547](https://github.com/xila-project/core/issues/547)
- [`core/README.md`](../../core/README.md)
- [`core/Cargo.toml`](../../core/Cargo.toml)
