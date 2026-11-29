# 0333. Bump the Xila version only in release pull requests

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded ([Core #814](https://github.com/xila-project/core/pull/814), [Core #276](https://github.com/xila-project/core/issues/276), [AGENTS.md](../../AGENTS.md))
- Crates: all
- Review trigger: The first Xila release is tagged, or the release policy changes.

## Context

Nothing has been released yet, so the workspace version stays at 0.1.0. The
policy was agreed on 2026-11-21 in Core #276: no version needs bumping before
0.1.0, and release preparation goes through a reviewable release pull request
with a changelog. The version drives `xila_version::RUNNING` and the native
application ABI (see [0322](0322-derive-core-compatibility-from-version.md)).
Bumping the version on each pull request adds review noise and can mismatch an
SDK with its firmware during development. Implemented in Core #814 (merged
2026-11-22); the first release is tracked in workspace #19.

## Decision

Do not bump the version on each merge before the first release. Prepare each version bump in a reviewable release pull request with a changelog, and move the version only when the release is tagged. Status and constant numbers are never reused or renumbered.

## Impact on the design priorities

- RAM: no cost.
- Flash memory: no cost.
- CPU time: no cost.
- Security and stability: one stable version number avoids mismatched SDK and firmware checks during development.
- Maintainability: version bumps become meaningful only at release time.

## Alternatives that were rejected

A minor bump on each pull request: rejected because nothing is released, so the bumps were noise. A separate ABI number could also drift from the workspace version.

## Consequences

Cross-repository dependencies stay on `main` with the exact commit in `Cargo.lock`. The version moves only with the `vX.Y.Z` release tag.

## References

- [Core #814](https://github.com/xila-project/core/pull/814)
- [Core #276: automate versioned release workflows](https://github.com/xila-project/core/issues/276)
- [workspace #19: Xila 0.1 release](https://github.com/xila-project/workspace/issues/19)
- [Releases section in AGENTS.md](../../AGENTS.md)
- [0322. Derive Core compatibility from the Xila version](0322-derive-core-compatibility-from-version.md)
