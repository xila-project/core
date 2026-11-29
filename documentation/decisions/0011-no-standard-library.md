# 0011. Keep Core usable without the Rust standard library

- Status: Accepted
- Date: 2025-02-12
- Source: Recorded ([Issue 69](https://github.com/xila-project/core/issues/69))
- Crates: all
- Review trigger: A required runtime dependency needs the Rust standard library on a bare-metal target.

## Context

Microcontrollers such as STM32 and Nordic nRF devices do not provide the services that the Rust standard library requires.

## Decision

Use `no_std` in portable Core crates. Use `alloc` when a portable crate needs heap storage. Keep host-only dependencies behind target selection or optional features.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Relying on `std` in every subsystem would exclude bare-metal targets.

## Consequences

The platform supplies services such as memory, timing and device access. Portable code uses embedded synchronization and asynchronous execution primitives.

## References

- [Pull request 76](https://github.com/xila-project/core/pull/76)
- [`AGENTS.md`](../../AGENTS.md)
