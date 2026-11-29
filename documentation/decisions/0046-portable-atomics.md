# 0046. Use portable atomics in runtime code

- Status: Accepted
- Date: 2026-11-18
- Source: Recorded ([Pull request 650](https://github.com/xila-project/core/pull/650))
- Crates: all
- Review trigger: All supported targets can implement the required atomic operations without a fallback.

## Context

Some supported processors provide atomic loads and stores but lack compare-and-swap. Repeated per-width conditional definitions made those targets hard to support.

## Decision

Use `portable-atomic` in runtime code. Leave the choice of backend features to the final firmware.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Per-width switches in each crate duplicate target support code. Selecting a fallback centrally can conflict with a target's synchronization mechanism.

## Consequences

Production code uses one atomic interface. Build scripts and host-only tests can use the standard library. The firmware selects the `portable-atomic` backend features; Core selects none, so a target without compare-and-swap (ESP32-C2, ESP32-C3, ESP32-S2) builds with the single-core assumption flag, and a `ci:bare-metal-no-cas` task checks that configuration ([pull request 650](https://github.com/xila-project/core/pull/650), 2026-11-18).

## References

- [`AGENTS.md`](../../AGENTS.md)
- [`Cargo.toml`](../../Cargo.toml)
- [`libraries/synchronization/src/arc.rs`](../../libraries/synchronization/src/arc.rs)
- [`clippy.toml`](../../clippy.toml)
