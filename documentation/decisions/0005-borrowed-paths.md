# 0005. Use borrowed paths for file system operations

- Status: Accepted
- Date: 2024-06-26
- Source: Recorded ([Commit `ffb6a6f2`](https://github.com/xila-project/core/commit/ffb6a6f29ba90516a179a2892ec6c20aff6d7f9f))
- Crates: `file_system`, `virtual_file_system`
- Review trigger: A path operation must retain its input after the call.

## Context

Most path operations can work with a string that the caller already owns. The source commit records the reason: a reference path avoids copying the path string, which is more memory efficient (commit `ffb6a6f2`, 2024-06-27). [Pull request 37](https://github.com/xila-project/core/pull/37) (2024-10-08) later applied the same reference API to the file system trait.

## Decision

Use borrowed paths for the file system contract. Use owned paths when the operation must keep or modify a path.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

An owned path for every operation would require unnecessary storage for transient strings.

## Consequences

The caller must keep borrowed path data valid for the operation.

## References

- [Pull request 10](https://github.com/xila-project/core/pull/10)
- [Pull request 37](https://github.com/xila-project/core/pull/37)
- [`libraries/file_system/src/lib.rs`](../../libraries/file_system/src/lib.rs)
