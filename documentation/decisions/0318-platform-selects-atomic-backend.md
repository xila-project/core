# 0318. Let the platform select the atomic backend

- Status: Accepted
- Date: 2026-11-18
- Source: Recorded ([Core #650](https://github.com/xila-project/core/pull/650))
- Crates: all
- Review trigger: A supported target lacks a correct portable atomic backend.

## Context

Some targets provide atomic loads and stores without compare-and-swap. Their drivers still need shared ownership and atomic updates.

## Decision

Use `portable-atomic` for device code and export `Arc` and `Weak` from `portable-atomic-util` through `synchronization`. Leave backend selection to the platform.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. The platform supplies the assumptions or critical-section implementation required by its target. Core avoids a separate shared ownership implementation.

## Alternatives that were rejected

Keep target-width conditionals and a custom critical-section fallback for shared ownership. These require Core to maintain two implementations.

## Consequences

Build scripts and host-only tests can use standard atomics. Embedded consumers must select a backend that fits their hardware.

## References

- [Shared ownership exports](../../libraries/synchronization/src/arc.rs)
- [Portable atomic lint rules](../../clippy.toml)
