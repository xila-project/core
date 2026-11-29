# 0067. Require an LVGL session for access to window state

- Status: Accepted
- Date: 2026-11-27
- Source: Recorded ([Pull request 899](https://github.com/xila-project/core/pull/899))
- Crates: `graphics`
- Review trigger: A new safe window operation can reach LVGL state outside a session.

## Context

A caller could access a window after another executor deleted it. The earlier lock convention did not require proof of access: safe code could skip the lock and race the LVGL thread running on another executor ([issue 673](https://github.com/xila-project/core/issues/673), [issue 674](https://github.com/xila-project/core/issues/674)). [Pull request 899](https://github.com/xila-project/core/pull/899) (2026-11-27) made the lock a type, not a convention, and closes those issues plus 713 and 714.

## Decision

Require an LVGL session for operations that read or change window objects. Use the process-wide graphics guard to open the scoped session. Defer deletion when a drop cannot take the lock.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A convention cannot prevent an unlocked access in safe code. Waiting in a destructor can deadlock a caller that already holds the lock.

## Consequences

The current API returns a guard and uses its scoped session helper. A synchronous caller can use the same session rule. The isolated atomic waker can operate without a session.

## References

- [Issue 674](https://github.com/xila-project/core/issues/674)
- [Issue 673](https://github.com/xila-project/core/issues/673)
- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md)
- [`subsystems/graphics/src/manager.rs`](../../subsystems/graphics/src/manager.rs)
