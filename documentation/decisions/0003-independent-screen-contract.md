# 0003. Keep screen device contracts independent of LVGL

- Status: Accepted
- Date: 2024-06-06
- Source: Recorded ([Commit `fd45d59a`](https://github.com/xila-project/core/commit/fd45d59a8d6f7174cfb1fbff18cf9e4f5d5f95f7), [Pull request 12](https://github.com/xila-project/core/pull/12), [Commit `e97ce06c`](https://github.com/xila-project/core/commit/e97ce06c1a7ee58372e4bacd0f2e5e5c8caa5a36))
- Crates: `device`, `graphics`
- Review trigger: A display operation requires information that the portable pixel contract cannot represent.

## Context

On 2024-06-06 the maintainer removed the LVGL dependency from the screen module (commit `fd45d59a`, "Remove LVGL as a screen dependency"): on both the ESP-IDF and the x86_64 host targets the module kept only the `embedded-graphics` pixel contract. On 2024-07-21 the remaining screen parts moved into the graphics subsystem, which uses the device pattern for display devices (commit `e97ce06c`). A screen driver moves pixels and reports display properties. An LVGL dependency in that contract couples the driver to one widget library.

## Decision

Keep LVGL in the graphics subsystem. Expose screen operations through a portable device contract.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Passing LVGL objects to the screen driver would require it to use LVGL types and lifecycle rules.

## Consequences

A display driver can implement the wire and pixel operations independently of LVGL.

## References

- [Commit `fd45d59a`](https://github.com/xila-project/core/commit/fd45d59a8d6f7174cfb1fbff18cf9e4f5d5f95f7)
- [Pull request 12](https://github.com/xila-project/core/pull/12)
- [Commit `e97ce06c`](https://github.com/xila-project/core/commit/e97ce06c1a7ee58372e4bacd0f2e5e5c8caa5a36)
- [`devices/src/screen.rs`](../../devices/src/screen.rs)
- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
