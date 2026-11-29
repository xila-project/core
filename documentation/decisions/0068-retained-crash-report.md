# 0068. Capture crash reports without allocating

- Status: Accepted
- Date: 2026-11-27
- Source: Recorded ([Pull request 902](https://github.com/xila-project/core/pull/902))
- Crates: `crash`, `task`, `log`
- Review trigger: The retained record no longer fits a supported target's crash buffer.

## Context

A panic can occur when the heap or file system is unavailable. A reset can lose ordinary log and task state.

## Decision

Write a bounded, checksummed record to retained memory. Capture the active task without taking a lock. Import the report after boot and rotate reports by total storage size.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Writing the full report through the file system in the panic handler would depend on services that might have failed.

## Consequences

The boot path can reject partial records. Retention requires platform support. The current log snapshot is empty while the log ring is absent.

## References

- [Issue 900](https://github.com/xila-project/core/issues/900)
- [`subsystems/crash/src/record.rs`](../../subsystems/crash/src/record.rs)
- [`subsystems/crash/src/persistence.rs`](../../subsystems/crash/src/persistence.rs)
