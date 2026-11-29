# 0057. Retain granted identity provenance through task descendants

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded ([Pull request 837](https://github.com/xila-project/core/pull/837))
- Crates: `task`, `users`
- Review trigger: A caller needs a trusted second identity grant in a marked task tree.

## Context

A launcher can start a program with an explicit identity, for the `sudo` command ([pull request 819](https://github.com/xila-project/core/pull/819)). A descendant must retain this provenance after reparenting or a credential change. An environment variable cannot carry provenance: any task can rewrite its own environment, and descendants are reparented to the root task when their parent exits.

## Decision

Mark the task when the launcher grants its identity. Inherit the mark on registration. Preserve it for the lifetime of the task.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Checking only the current user or parent cannot distinguish an explicit launch grant after those values change.

## Consequences

Ordinary credential changes do not grant the mark. A new task that reuses an identifier does not inherit a prior task's mark.

## References

- [Pull request 819](https://github.com/xila-project/core/pull/819)
- [`subsystems/task/src/manager/properties.rs`](../../subsystems/task/src/manager/properties.rs)
- [`subsystems/task/src/manager/metadata.rs`](../../subsystems/task/src/manager/metadata.rs)
