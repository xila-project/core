# 0035. Delegate partition table handling to mbrman

- Status: Accepted
- Date: 2026-11-11
- Source: Recorded ([Pull request 604](https://github.com/xila-project/core/pull/604))
- Crates: `file_system`
- Review trigger: A required partition format cannot use the current block device interface.

## Context

The file system needs to parse and write Master Boot Record (MBR) partition tables on block devices.

## Decision

Use `mbrman` for MBR encoding and decoding. Keep the Xila block device and partition interfaces.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Keeping a private implementation would retain duplicate partition table parsing and serialization.

## Consequences

The adapter still translates storage operations and errors to the Xila contracts.

## References

- [`libraries/file_system/src/lib.rs`](../../libraries/file_system/src/lib.rs)
- [Issue 350](https://github.com/xila-project/core/issues/350)
