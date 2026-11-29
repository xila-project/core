# 0003. Keep screen device contracts independent of LVGL

- Status: Accepted
- Date: 2024-06-06
- Source: Inferred
- Crates: `device`, `graphics`
- Review trigger: A display operation requires information that the portable pixel contract cannot represent.

## Context

No recorded decision was found. This record is inferred from the code and the history; it states the probable reasons, not a recorded decision.

A screen driver moves pixels and reports display properties. An LVGL dependency in that contract couples the driver to one widget library.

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
- [Commit `e97ce06c`](https://github.com/xila-project/core/commit/e97ce06c1a7ee58372e4bacd0f2e5e5c8caa5a36)
- [`devices/src/screen.rs`](../../devices/src/screen.rs)
- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
