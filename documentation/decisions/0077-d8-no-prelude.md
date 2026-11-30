# 0077. Keep facade imports explicit

- Status: Accepted
- Date: 2026-10-27
- Source: Recorded ([Pull request 549](https://github.com/xila-project/core/pull/549))
- Crates: `xila`
- Review trigger: An import inventory finds the same small set of names in most facade callers.

## Context

The structure audit found little overlap in the types that facade callers import. Common names such as `Manager` also identify different types across crates.

## Decision

Keep the facade free of a general `xila::prelude`. Require callers to import names from the domains that own them.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A common wildcard prelude would hide the source of names and increase name collisions.

## Consequences

The approved structure audit keeps explicit imports. The workspace lint table sets `clippy::wildcard_imports` to `allow` ([pull request 930](https://github.com/xila-project/core/pull/930)). The export migration enables the warning in five crates through crate-level attributes ([pull request 941](https://github.com/xila-project/core/pull/941)). A future proposal for a small set of file system traits needs evidence of repeated imports.

## References

- [Pull request 930](https://github.com/xila-project/core/pull/930)
- [Pull request 941](https://github.com/xila-project/core/pull/941)
- [`core/src/lib.rs`](../../core/src/lib.rs)
- [0070. Expose domain modules and explicit crate-root types](0070-d1-explicit-exports.md)
