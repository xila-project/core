# 0212. Keep native process resources outside suspended call frames

- Status: Accepted
- Date: 2026-11-21
- Source: Recorded ([Core #797](https://github.com/xila-project/core/pull/797))
- Crates: xila-abi-application, xila-native-loader, xila-stackful, xila-virtual-file-system
- Review trigger: A new native operation needs a resource across a suspension.

## Context

Cancellation discards native call frames without unwinding them. A resource that
remains in such a frame can leak or hold a namespace lock after the process
ends.

## Decision

Keep process resources in host-owned state and track open handles with links
inside their allocations. Move temporary resources into cancellable futures when
a call must wait. Stop other coroutines and drop their cancellable waits before
releasing host state.

## Impact on the design priorities

- The registry uses one pointer per process and no separate allocation per
  handle. Measured type layouts on Cortex-M4F with Rust 1.97.0: the link is
  12 bytes per handle, the registry 4 bytes per process, and the host state grew
  from 384 to 392 bytes (Core #797, 2026-11-21).
- Flash use is not measured.
- Registering or removing a handle uses a bounded number of pointer updates.
  Processor time is not measured.
- Cancellation can release resources without executing application code.
- Normal return, explicit exit and cancellation share the same cleanup order.

## Alternatives that were rejected

Reject a growable tracking array (`Vec`): it adds a header of 8 bytes per entry,
reallocation and an OutOfMemory failure on every `open` (Core #797). Reject
relying on native stack unwinding for cleanup: cancellation discards call frames
without running destructors (Core #731, Core #797). Reject tracking handles per
task in the virtual file system: the registry in the ABI owns them (Core #797).

## Consequences

Path calls own their path and namespace lock in a cancellable future.
Cancellation can still leave a partial file system operation.
[0220](0220-tag-native-handle-links.md) reduces the link size.

## References

- [Cancellation ownership problem](https://github.com/xila-project/core/issues/731)
- [Host ownership and registry](https://github.com/xila-project/core/pull/797)
- [Cancellation and lock release](https://github.com/xila-project/core/pull/826)
- [Ownership rules](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/README.md#ownership-and-cancellation)
