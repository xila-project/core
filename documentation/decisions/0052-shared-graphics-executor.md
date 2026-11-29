# 0052. Use one generated graphics executor

- Status: Accepted
- Date: 2026-11-20
- Source: Recorded ([Pull request 783](https://github.com/xila-project/core/pull/783))
- Crates: `graphics`
- Review trigger: A third transport needs graphics behavior that the current transport interface cannot express.

## Context

The native and WebAssembly graphics transports need the same validation, object ownership and events. A second dispatcher would duplicate those rules.

## Decision

Generate the Core executor and bindings from one declaration. Let Core own the session, process state, events and extension calls. Adapt pointer, string and buffer access through `Transport`.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Exposing raw LVGL functions through a transport would bypass object ownership and process cleanup. Independent dispatchers would also let their behavior diverge.

## Consequences

Both transports share the same call identifiers. The executor releases each process's graphics resources through its state.

## References

- [Issue 781](https://github.com/xila-project/core/issues/781)
- [Pull request 789](https://github.com/xila-project/core/pull/789)
- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
