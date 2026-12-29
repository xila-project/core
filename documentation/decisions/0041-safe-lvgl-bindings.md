# 0041. Adopt typed sessions for access to LVGL

- Status: Accepted
- Date: 2026-11-13
- Source: Recorded ([Pull request 626](https://github.com/xila-project/core/pull/626))
- Crates: `graphics`
- Review trigger: A required LVGL operation cannot run through a session or a guarded raw call.

## Context

Raw object pointers do not express a valid lifetime or exclusive access to LVGL. Core needs to handle objects that a parent can delete. The earlier official LVGL Rust wrapper had build problems, so [pull request 34](https://github.com/xila-project/core/pull/34) (2024-09-23) moved first to generated `lvgl_rust_sys` bindings and direct C calls (0008).

## Decision

Supersedes 0008.

Use `lvgl-rust` sessions for scoped access. Use handles when an object must outlive that scope. Keep raw calls for operations that need them under the same lock.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Using raw pointers throughout would require each operation to repeat its proof of lifetime and access.

## Consequences

A borrowed view is valid only during a session. Handle lookup can fail when LVGL deletes the object. The window API adds further session requirements.

## References

- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
- [0067. Require an LVGL session for access to window state](0067-graphics-session.md)
- [0042. Use process-scoped LVGL handles](0042-lvgl-object-identity.md)
- 0008. Use the LVGL C interface through generated Rust bindings (superseded by 0041; see the index)
