# 0045. Select memory regions by capability

- Status: Accepted
- Date: 2026-11-18
- Source: Recorded ([Pull request 657](https://github.com/xila-project/core/pull/657))
- Crates: `memory`
- Review trigger: A target needs a capability that the current region descriptors cannot represent.

## Context

Some devices have memory that cannot execute code, serve a direct memory access controller or remain available with the cache off.

## Decision

Request hardware capabilities instead of a physical region. Use static region descriptors and header-free free lists. Require the caller's layout to satisfy a qualifying region's direct memory access alignment.

## Impact on the design priorities

- RAM: A Cortex-M and RISC-V probe measured 36 bytes for one region and 64 bytes for two regions, and 76 bytes for two regions with the default Debug counters; the `esp_alloc` 0.11.0 linked-list baseline measured 100 bytes on RISC-V ([pull request 657](https://github.com/xila-project/core/pull/657), 2026-11-18).
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Silently rounding a layout would give the allocator a different size on release. A per-allocation header would cost RAM on every block. Guessing a block's direct memory access capability from its address was removed; reallocation now takes the allocation's capability flags so a block cannot land in a region it cannot use ([pull request 733](https://github.com/xila-project/core/pull/733), 2026-11-19).

## Consequences

The platform controls placement order and capability mapping. A request can fail even when another region has free space.

## References

- [`subsystems/memory/README.md`](../../subsystems/memory/README.md)
- [Pull request 733](https://github.com/xila-project/core/pull/733)
