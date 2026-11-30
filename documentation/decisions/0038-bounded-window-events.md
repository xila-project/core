# 0038. Bound window events and preserve complete input gestures

- Status: Accepted
- Date: 2026-11-13
- Source: Recorded ([Pull request 622](https://github.com/xila-project/core/pull/622))
- Crates: `graphics`
- Review trigger: A measured workload drops a required lifecycle or input completion event.

## Context

An unbounded queue can retain input events faster than a window consumes them. Losing only the end of a gesture can leave a client in the wrong state.

## Decision

Keep a bounded window event queue. Reserve space for release events and a close request. Coalesce or discard eligible events under pressure.

## Impact on the design priorities

- RAM: the queue is a fixed ring of 16 slots stored inline in the window: 520 bytes on x86_64 after the change, 352 bytes growable before; on 32-bit targets 456 bytes are expected instead of 296 ([pull request 622](https://github.com/xila-project/core/pull/622), 2026-11-13). Reserving one slot for close requests did not increase the capacity ([pull request 907](https://github.com/xila-project/core/pull/907), 2026-11-28).
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

An unbounded queue uses memory in proportion to the backlog. Unconditional oldest-first eviction can lose a release or close request.

## Consequences

Consumers can see event loss through counters. They must continue to drain events to avoid discarding new input.

## References

- [Pull request 806](https://github.com/xila-project/core/pull/806)
- [Pull request 818](https://github.com/xila-project/core/pull/818)
- [Pull request 907](https://github.com/xila-project/core/pull/907)
- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
