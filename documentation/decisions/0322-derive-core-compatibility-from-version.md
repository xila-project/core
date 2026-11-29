# 0322. Derive Core compatibility from the Xila version

- Status: Accepted
- Date: 2026-11-21
- Source: Recorded ([Core #810](https://github.com/xila-project/core/pull/810))
- Crates: `xila-version`
- Review trigger: The shared application compatibility policy changes.

## Context

Core needs a single running version and a compatibility predicate that does not import package verification.

## Decision

Derive `xila_version::RUNNING` at compile time from the workspace major and minor version. Before 1.0, require both components to match. From 1.0, require the same major and a running minor at least as high as the declared minor. Ignore the patch component.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. Core computes the running version at build time. Shared boundary cases check that the local compatibility rule agrees with package manifests.

## Alternatives that were rejected

Maintain an independent compatibility number or add a package manifest dependency to hold the predicate. A separate number can drift from the workspace version. A dependency crosses the Core boundary.

## Consequences

Core maintains a dependency-free predicate. A rule change requires matching boundary cases in both implementations.

## References

- [Version predicate and tests](../../libraries/version/src/lib.rs)
- [Xila release policy](https://github.com/xila-project/core/issues/276)
