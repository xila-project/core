# 0023. Expose system shutdown as a device command

- Status: Rejected
- Date: 2026-10-22
- Source: Recorded ([Pull request 502](https://github.com/xila-project/core/pull/502))
- Crates: `lifecycle`, `device`, `virtual_file_system`
- Review trigger: The lifecycle subsystem needs to expose requests to a new restricted caller.

## Context

An early shutdown proposal needed a common request path for several runtimes. It used VFS device permissions to restrict requests.

## Decision

The proposal placed the shutdown request and state query on a privileged character device. It used an atomic controller to accept one request.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

The final design keeps the request in the lifecycle subsystem. It uses the power device for the hardware action after the shutdown stages.

## Consequences

The proposal did not merge. The system lifecycle record describes the implemented request and hardware boundaries. The unmerged proposal itself warned that the virtual file system shutdown did not yet flush or unmount storage, so its stopped phase could not be treated as permission to cut hardware power.

## References

- [Issue 503](https://github.com/xila-project/core/issues/503)
- [0036. Separate shutdown from hardware power control](0036-system-lifecycle.md)
