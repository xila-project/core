# 0334. Keep Core crates off crates.io before the first release

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded ([Core #814](https://github.com/xila-project/core/pull/814), [Core #282](https://github.com/xila-project/core/issues/282), [AGENTS.md](../../AGENTS.md))
- Crates: all
- Review trigger: The interface of an application-facing crate becomes stable, around the 1.0 release.

## Context

Third-party application and driver authors asked for the application-facing
crates on crates.io. Before 1.0, breaking changes are allowed and frequent, and
a crates.io version is permanent: it can only be yanked. Cross-repository
dependencies today use `branch = "main"` with the exact commit in
`Cargo.lock`. The decision is recorded in Core #282 ("Decision (November
2026)", status re-checked 2026-11-27): on 2026-11-24 the maintainer decided to
publish later and only the guest bindings and the native SDK, and the issue was
narrowed the same day.

## Decision

Do not publish the Core workspace to crates.io before the first release. Core operating-system crates stay off crates.io. Publish only the application-facing crates, the WebAssembly guest bindings and the native SDK, once their interfaces are stable around 1.0. Those crates must not depend on Git-only or patched crates, and they need a declared versioning policy.

## Impact on the design priorities

- RAM: no cost.
- Flash memory: no cost.
- CPU time: no cost.
- Security and stability: no premature frozen interfaces that would block security fixes.
- Maintainability: one distribution channel, Git plus the GitHub release flow, until 1.0.

## Alternatives that were rejected

Publishing the whole workspace now: rejected because published versions are
permanent and publishing would force ordered releases across about 40 crates.
Third-party authors already use Git dependencies. Publishing only some crates
now: rejected because their interfaces are not stable and their dependency trees
still contain Git-only crates: the pinned corosensei fork (Core #802) and the
vendored `littlefs2-sys` copy that shadows the published crate (Core #803,
Core #282 status of 2026-11-27).

## Consequences

Kernel subsystems, drivers, firmware, examples and test crates stay `publish = false` or unpublished. Revisit this decision at 1.0 with a new record.

## References

- [Core #282](https://github.com/xila-project/core/issues/282)
- [Core #276: release policy](https://github.com/xila-project/core/issues/276)
- [Core #814](https://github.com/xila-project/core/pull/814)
- [Releases section in AGENTS.md](../../AGENTS.md)
