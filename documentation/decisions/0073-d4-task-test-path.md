# 0073. Resolve the default task test path at the call site

- Status: Accepted
- Date: 2026-11-12
- Source: Recorded (re-affirmed 2026-11-12 in [Pull request 616](https://github.com/xila-project/core/pull/616), which kept the macros unchanged; the default has been present since the 2026-10-17 layout refactor)
- Crates: `task`, `xila`
- Review trigger: The same test defaults cause repeated overrides in Core or its consumers.

## Context

Core already has many `#[task::test]` uses. Changing the default would move repeated path arguments into Core.

## Decision

Keep the test attribute's default path as `task`. Resolve that name at the caller. Keep `task_path` available for explicit overrides.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Automatically discovering the dependency would add a build dependency. Making `xila::task` the default would require overrides in Core.

## Consequences

The approved structure audit retains the behavior shown in the task macros. The macro emits the literal path `task`; the caller must have a crate or module named `task` in scope. Callers can bind `task` directly in scope.

## References

- [Pull request 457](https://github.com/xila-project/core/pull/457)
- [`subsystems/task/task_macros/src/lib.rs`](../../subsystems/task/task_macros/src/lib.rs)
- [0076. Keep internal dependencies on individual Core crates](0076-d7-facade-boundary.md)
