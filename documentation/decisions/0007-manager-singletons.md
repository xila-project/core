# 0007. Keep subsystem managers in process-wide singletons

- Status: Superseded by 0017
- Date: 2024-07-06
- Source: Recorded ([Commit `fcb48b00`](https://github.com/xila-project/core/commit/fcb48b002a36aa0bcf80290002d44096e7cfcc8c), [Pull request 15](https://github.com/xila-project/core/pull/15), [Pull request 16](https://github.com/xila-project/core/pull/16), [Pull request 17](https://github.com/xila-project/core/pull/17))
- Crates: `task`, `users`, `virtual_file_system`
- Review trigger: A test or platform needs more than one runtime manager.

## Context

Shared access to a manager needed a way to locate it. Reference-counted ownership imposed bookkeeping on access to a manager that lived for the process.

## Decision

Publish a process-wide manager. Let callers find that manager without carrying an owned reference.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Cloning a reference-counted manager handle would keep ownership bookkeeping for an object with a process-wide lifetime.

## Consequences

Callers could locate the manager without passing references. Tests could not easily supply separate runtime managers. [Pull request 246](https://github.com/xila-project/core/pull/246) (2026-10-09) removed the singletons; [0017](0017-explicit-managers.md) now governs manager passing.

## References

- [Commit `82495961`](https://github.com/xila-project/core/commit/8249596191472c56ba73cb35c82d307aff1b493d)
- [Commit `2cb6b499`](https://github.com/xila-project/core/commit/2cb6b4997b1727b610590eb3d2062e6113cec2f6)
- [Pull request 15](https://github.com/xila-project/core/pull/15)
- [Pull request 16](https://github.com/xila-project/core/pull/16)
- [Pull request 17](https://github.com/xila-project/core/pull/17)
- [Pull request 246](https://github.com/xila-project/core/pull/246)
