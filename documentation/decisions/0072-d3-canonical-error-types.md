# 0072. Use the shared error paths and standard conversions

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Pull request 931](https://github.com/xila-project/core/pull/931))
- Crates: `io_error`, `file_system`, `virtual_file_system`, `network`, `task`, `users`, `time`
- Review trigger: A conversion would introduce a dependency cycle or discard a required error detail.

## Context

Duplicate aliases and a custom conversion trait obscured the shared error type. The conversions also pulled runtime dependencies into lower layers.

## Decision

Use `io_error::Kind` and `io_error::Result` directly. Use `From` for subsystem error conversions. Remove the duplicate aliases.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Keeping intermediate aliases would retain multiple spellings and make the dependency edges harder to remove.

## Consequences

The previous kind identifiers remain stable. The file system no longer depends on task for error conversion. Time no longer depends on the file system for this purpose.

## References

- [Pull request 753](https://github.com/xila-project/core/pull/753)
- [`libraries/io_error/README.md`](../../libraries/io_error/README.md)
- [0053. Use one input and output error catalog](0053-unified-input-output-errors.md)
