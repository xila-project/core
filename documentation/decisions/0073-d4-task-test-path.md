# 0073. Resolve the default task test path at the call site

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Pull request 616](https://github.com/xila-project/core/pull/616))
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

The approved structure audit retains the behavior shown in the task macros. Callers can bind `task` directly in scope.

## References

- [`subsystems/task/task_macros/src/lib.rs`](../../subsystems/task/task_macros/src/lib.rs)
- [0076. Keep internal dependencies on individual Core crates](0076-d7-facade-boundary.md)
