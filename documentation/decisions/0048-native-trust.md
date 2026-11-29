# 0048. Treat native code as trusted in Core

- Status: Accepted
- Date: 2026-10-25
- Source: Recorded ([Pull request 527](https://github.com/xila-project/core/pull/527))
- Crates: `task`, `users`, `virtual_file_system`, `graphics`
- Review trigger: A supported target can isolate native processes with a hardware protection boundary.

## Context

Native programs on microcontrollers can share the kernel address space. Permission APIs still need to detect accidental use of the wrong task context. [Pull request 527](https://github.com/xila-project/core/pull/527) (2026-10-25) records the policy: native code is trusted kernel code; the VFS checks prevent metadata and API misuse between native components, not isolation; untrusted code belongs in the WebAssembly runtime.

## Decision

Treat native callers as trusted. Apply task and file permissions consistently. Require a checked boundary for WebAssembly guests.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Treating individual native handles as an isolation boundary would promise protection that the shared address space cannot provide.

## Consequences

A native operation can use direct backend access. The host must restrict guest memory and resource access.

## References

- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
- [Pull request 725](https://github.com/xila-project/core/pull/725)
- [Pull request 899](https://github.com/xila-project/core/pull/899)
