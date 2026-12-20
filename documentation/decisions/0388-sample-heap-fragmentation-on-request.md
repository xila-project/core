# 0388. Sample heap fragmentation on request

- Status: Accepted
- Date: 2026-12-20
- Source: Recorded ([Core issue 1318](https://github.com/xila-project/core/issues/1318))
- Crates: `memory`
- Review trigger: A board cannot sample its free list within its interrupt latency limit.

## Context

The slab study measured fragmentation in host replays. A board needs per-region
free space measurements to diagnose allocation failures.

## Decision

With the optional `heap_statistics` feature, report free bytes, the largest
free block and the free block count for one region per request. Include its
capabilities and direct memory access alignment. Read the free list under the
allocator lock. Leave the existing aggregate queries independent of this walk.

## Impact on the design priorities

- RAM: The allocator keeps no additional state.
- Flash memory: The optional feature adds the query code and its allocator
  dispatch entry.
- CPU time: The query visits each free block in the requested region. Allocation
  and release do the same work with or without the feature.

## Alternatives that were rejected

A minimum free byte count since initialization requires a counter and work on
the allocation path. The current snapshot is sufficient for the first board
measurements.

## Consequences

Each region is sampled independently. The largest free block is a raw span.
Whether a request fits also depends on its size, alignment and placement policy.
