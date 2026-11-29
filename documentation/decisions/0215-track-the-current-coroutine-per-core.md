# 0215. Track the current coroutine separately on each processor core

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded ([Core #893](https://github.com/xila-project/core/pull/893))
- Crates: xila-stackful
- Review trigger: A bare-metal target needs more than eight current-coroutine slots.

## Context

A single bare-metal current-coroutine pointer mixes the state of executors on
different processor cores.

## Decision

Give each supported processor core a current-coroutine slot. Use index zero by
default. Let firmware register the core identifier provider before starting
coroutines on other cores.

## Impact on the design priorities

- The bare-metal table has eight pointer slots.
- Flash use is not measured.
- Processor time is not measured.
- A core reads its own coroutine state. Interrupt handlers must not invoke
  coroutine operations.
- Single-core firmware needs no provider configuration.

## Alternatives that were rejected

Reject a single shared pointer on multiple cores. Keep Linux thread-local
storage where the host provides it.

## Consequences

Firmware must supply correct identifiers and a critical section implementation
that excludes other cores. Each coroutine remains on its own executor.

## References

- [Per-core slot decision](https://github.com/xila-project/core/pull/893)
- [Current coroutine contract](https://github.com/xila-project/core/blob/9192cac4/libraries/stackful/README.md)
