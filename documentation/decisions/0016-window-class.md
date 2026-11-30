# 0016. Give windows an LVGL class and an explicit owner

- Status: Accepted
- Date: 2026-05-27
- Source: Recorded ([Pull request 229](https://github.com/xila-project/core/pull/229))
- Crates: `graphics`
- Review trigger: A window feature cannot follow the LVGL parent deletion lifecycle.

## Context

LVGL manages an object tree and can delete the child objects when it deletes a parent. Xila needs a window abstraction that follows that lifecycle. [Pull request 229](https://github.com/xila-project/core/pull/229) (2026-05-27) made `OwnedWindow` the single window owner type across the executables.

## Decision

Implement the window as an LVGL class. Use `OwnedWindow` as the Rust owner. Keep window-specific state with the LVGL object.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A generic LVGL object plus separately managed window state requires callers to coordinate two lifetimes.

## Consequences

Window deletion follows the LVGL lifecycle. The graphics session rules also apply to window access and deletion.

## References

- [Issue 228](https://github.com/xila-project/core/issues/228)
- [Pull request 899](https://github.com/xila-project/core/pull/899)
- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
