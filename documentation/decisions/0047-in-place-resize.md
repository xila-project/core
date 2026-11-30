# 0047. Resize heap blocks in place when possible

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Pull request 709](https://github.com/xila-project/core/pull/709))
- Crates: `memory`
- Review trigger: A 32-bit heap benchmark finds more fragmentation or failed growth with the current policy.

## Context

Allocating a second block before release can exhaust RAM even when a small resize fits the first block's region.

## Decision

Try an in-place resize before moving a block. Preserve required memory capabilities when a move is necessary. Keep the original allocation valid if the operation fails.

## Impact on the design priorities

- RAM: In-place growth avoids allocating a second block. In a freestanding probe (Rust 1.97.0, opt-level=z, fat LTO), a two-region manager without Debug uses 48 bytes instead of 64 bytes of manager state on a 32-bit target ([pull request 709](https://github.com/xila-project/core/pull/709), 2026-11-19).
- Flash memory: the same probe measures `.text` 2,044 to 2,284 bytes for a two-region manager without Debug on `thumbv7em-none-eabihf`; the rejected `rlsf` allocator measured 444 to 1,432 bytes of control block per region against 20 bytes here.
- CPU time: not measured on hardware; 46 host tests including Miri pass.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Always allocating, copying and freeing requires more peak memory and copies data even for some shrinks.

## Consequences

Growth can finish without a copy when an adjacent free span can satisfy it. A moved block still needs a capable destination region.

## References

- [Issue 662](https://github.com/xila-project/core/issues/662)
- [Issue 715](https://github.com/xila-project/core/issues/715)
- [Issue 716](https://github.com/xila-project/core/issues/716)
- [Pull request 733](https://github.com/xila-project/core/pull/733)
- [`subsystems/memory/README.md`](../../subsystems/memory/README.md)
