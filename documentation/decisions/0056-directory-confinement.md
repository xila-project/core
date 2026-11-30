# 0056. Enforce directory confinement during path resolution

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded ([Pull request 815](https://github.com/xila-project/core/pull/815))
- Crates: `file_system`, `virtual_file_system`
- Review trigger: A new backend cannot guarantee confined path operations.

## Context

A text prefix check cannot contain lookup through symbolic links. A rename can also replace a path between validation and use.

## Decision

Resolve relative to a granted directory. Revalidate the root without following replacement links. Keep directory handles through traversal where the backend supports entry operations. Reject a backend that cannot guarantee confinement.

## Impact on the design priorities

- RAM: in a Rust 1.97.0 `thumbv7em-none-eabihf` layout probe, the ABI directory value is 12 bytes (24 bytes with the registry link) after the change, 20 and 32 bytes before; a distinct registered directory capability on LittleFS retains 196 bytes of fixed state plus two path buffers and eight retained allocations ([pull request 908](https://github.com/xila-project/core/pull/908), 2026-11-28).
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Checking only an input path string cannot account for links or a concurrent namespace change.

## Consequences

The resolver handles links and mount transitions inside the allowed root. Backends that use paths can refuse a mutation that would invalidate a pinned directory.

## References

- [Issue 476](https://github.com/xila-project/core/issues/476)
- [Pull request 908](https://github.com/xila-project/core/pull/908)
- [`subsystems/virtual_file_system/src/file_system/links.rs`](../../subsystems/virtual_file_system/src/file_system/links.rs)
- [`subsystems/virtual_file_system/src/file_system/utilities.rs`](../../subsystems/virtual_file_system/src/file_system/utilities.rs)
