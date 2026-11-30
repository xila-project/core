# 0302. Use mold for Linux host linking

- Status: Accepted
- Date: 2026-10-02
- Source: Recorded ([Core #242](https://github.com/xila-project/core/pull/242))
- Crates: all
- Review trigger: A supported Linux host lacks mold or a comparison shows a faster supported linker.

## Context

Core builds and links native executables for host validation. Link time adds to
the time of each check, and the hosted jobs should use the same linker as local
builds (Core #242, 2026-10-02, adds Clang and mold to the CI package set for
faster native builds).

## Decision

Use Clang to drive mold when linking for `x86_64-unknown-linux-gnu`. Install both tools for the Linux host build jobs.

## Impact on the design priorities

RAM, flash memory and runtime processor time were not measured. The decision targets build time. The source gives no link-time measurement.

## Alternatives that were rejected

Keep the default linker for Linux host checks. That would leave the local and hosted linker setup different.

## Consequences

The Linux host jobs and local builds use the same linker settings. Host builders need Clang and mold.

## References

- [Clang and mold for faster native builds](https://github.com/xila-project/core/pull/242)
- [Cargo linker settings](../../.cargo/config.toml)
- [Continuous integration guide](../../tools/ci/README.md)
