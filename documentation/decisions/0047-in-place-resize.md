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

- RAM: In-place growth avoids allocating a second block. The memory subsystem README gives block alignment and probe results for the current allocator.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Always allocating, copying and freeing requires more peak memory and copies data even for some shrinks.

## Consequences

Growth can finish without a copy when an adjacent free span can satisfy it. A moved block still needs a capable destination region.

## References

- [Pull request 733](https://github.com/xila-project/core/pull/733)
- [`subsystems/memory/README.md`](../../subsystems/memory/README.md)
