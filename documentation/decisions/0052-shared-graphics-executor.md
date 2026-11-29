# 0052. Use one generated graphics executor

- Status: Accepted
- Date: 2026-11-20
- Source: Recorded ([Pull request 783](https://github.com/xila-project/core/pull/783))
- Crates: `graphics`
- Review trigger: A third transport needs graphics behavior that the current transport interface cannot express.

## Context

The native and WebAssembly graphics transports need the same validation, object ownership and events. A second dispatcher would duplicate those rules. The maintainer recorded the decision in [issue 781](https://github.com/xila-project/core/issues/781) on 2026-11-20: one graphics service in Core, with two thin transports.

## Decision

Generate the Core executor and bindings from one declaration. Let Core own the session, process state, events and extension calls. Adapt pointer, string and buffer access through `Transport`.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: in a Cortex-M4 (`thumbv7em-none-eabihf`) probe with opt-level=z and fat LTO, the change reduces the flash total from 258,740 to 255,984 bytes (-2,756 bytes, -1.1 percent), `.text` 167,196 to 164,068 bytes and `.rodata` 91,544 to 91,916 bytes ([pull request 783](https://github.com/xila-project/core/pull/783), 2026-11-20); it also removes a second host-side bindgen pass (26 s wall on a cold host build).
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
