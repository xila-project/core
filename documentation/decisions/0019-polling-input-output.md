# 0019. Use one polling contract for device input and output

- Status: Accepted
- Date: 2026-10-19
- Source: Recorded ([Pull request 447](https://github.com/xila-project/core/pull/447), [Issue 252](https://github.com/xila-project/core/issues/252))
- Crates: `file_system`, `virtual_file_system`
- Review trigger: A driver cannot cancel its pending operation through the shared contract.

## Context

Device operations may complete immediately or wait for input, output space or another resource. Separate blocking and asynchronous interfaces duplicated implementations.

## Decision

Use `Poll<Result<usize>>` with a task context for base operations. A pending driver registers a waker. The VFS cancels registrations on completion or when the caller drops the operation. Synchronous backends complete with `Ready`; explicit `_sync` adapters probe the polling API once, cancel registrations and map `Pending` to `RessourceBusy`.

## Impact on the design priorities

- RAM: the readiness plumbing adds no heap allocation per poll, registration or notification; pipe tests assert zero allocations in steady-state input and output and in wake and cancel paths ([pull request 447](https://github.com/xila-project/core/pull/447), 2026-10-19, host workspace run: 960 tests passed).
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A second read interface and a VFS busy retry would duplicate behavior or make the executor spin.

## Consequences

A nonblocking file makes one probe and returns `WouldBlock` on pending work. Per-open state holds pending operation data. Synchronous LittleFS C callbacks use the `_sync` adapters, reject short transfers and return `LFS_ERR_IO` instead of spinning.

## References

- [Issue 252](https://github.com/xila-project/core/issues/252)
- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
- [`drivers/README.md`](../../drivers/README.md)
- [`AGENTS.md`](../../AGENTS.md)
