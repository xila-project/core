# 0017. Pass runtime managers explicitly

- Status: Accepted
- Date: 2026-10-09
- Source: Recorded ([Pull request 246](https://github.com/xila-project/core/pull/246))
- Crates: `task`, `users`, `time`, `network`, `virtual_file_system`
- Review trigger: A target requires an explicit manager reference that exceeds its memory budget.

## Context

Module-wide singletons hide dependencies and make it difficult to run an independent subsystem in a test. [Pull request 246](https://github.com/xila-project/core/pull/246) records the reasons for explicit references: they make dependencies visible and improve modularity, testability and clarity, and they let tests supply their own managers.

## Decision

Supersedes 0007.

Pass manager references to constructors and runtime assembly. Keep services explicit when another subsystem depends on them.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A singleton lookup in every module would hide the required services from the caller.

## Consequences

The caller supplies the correct manager instances. Tests can supply independent managers where a service permits them.

## References

- [`subsystems/README.md`](../../subsystems/README.md)
- 0007. Keep subsystem managers in process-wide singletons (superseded by 0017; see the index)
