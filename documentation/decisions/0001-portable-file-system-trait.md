# 0001. Separate file operations from the host implementation

- Status: Accepted
- Date: 2023-11-20
- Source: Inferred
- Crates: `file_system`
- Review trigger: A backend requires a host-only type in the file system contract.

## Context

No recorded decision was found. This record is inferred from the code and the history; it states the probable reasons, not a recorded decision.

The initial file system implementation targeted Linux. A backend contract lets the same file operations serve another storage implementation.

## Decision

Define file system operations and path types separately from the host driver. Keep the implementation of host operations in the host backend.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Using host-specific file types throughout Core would make other storage implementations depend on the host interface.

## Consequences

The first backend used the host file system. The later virtual file system used this separation to select backends by mount.

## References

- [Commit `4b917e43`](https://github.com/xila-project/core/commit/4b917e438265ea879929419e8a6e307a79beac9e)
- [Commit `357765aa`](https://github.com/xila-project/core/commit/357765aad7532de60f63700711707f3936cc62fe)
- [Pull request 3](https://github.com/xila-project/core/pull/3)
- [`libraries/file_system/src/lib.rs`](../../libraries/file_system/src/lib.rs)
- [0006. Separate file paths from file system implementations](0006-virtual-file-system.md)
