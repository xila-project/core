# 0313. Keep inference state in the backend

- Status: Accepted
- Date: 2026-11-09
- Source: Recorded ([Core #582](https://github.com/xila-project/core/pull/582))
- Crates: `xila-neural-network`, `xila-drivers-neural-network`
- Review trigger: An inference engine cannot expose tensor views over its own execution storage.

## Context

The same inference interface must support different engines and accelerators. Copying tensors into adapter buffers adds storage.

## Decision

Define a portable `Backend` trait. Store the concrete backend and execution state by value. Borrow tensor views from the execution state. Keep command definitions and the generic adapter in their respective device and driver crates.

## Impact on the design priorities

The adapter adds no tensor staging buffers, backend allocation or dynamic
dispatch. In Platforms, the reference classifier opens with exactly three
allocations (arena, counters, context) and its later write, compute and read
cycles allocate zero (Core #582, 2026-11-09). Core has no inference engine
dependency: model loading, read-only memory and heap ownership stay in
Platforms. The abstraction models runtimes, not individual neural-network
operators (Core #391, Core #399). Flash memory and processor time were not
measured. Each open has independent execution state. A failed inference
invalidates its output.

## Alternatives that were rejected

Use an engine-specific interface in Core or copy tensor data through an intermediate buffer. Either choice would bind Core to an engine or duplicate tensor storage.

## Consequences

Engines supply their own execution storage. The layout change keeps inference engine dependencies outside Core.

## References

- [Backend interface](https://github.com/xila-project/core/pull/582)
- [Runtime abstraction scope](https://github.com/xila-project/core/issues/391)
- [Neural-network roadmap](https://github.com/xila-project/core/issues/399)
- [Inference backend interface](../../libraries/neural_network/README.md)
- [Contract and adapter layout](https://github.com/xila-project/core/pull/593)
