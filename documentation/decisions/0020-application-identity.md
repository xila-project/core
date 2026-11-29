# 0020. Authorize shared state through application identities

- Status: Superseded by 0032
- Date: 2026-10-20
- Source: Recorded ([Pull request 477](https://github.com/xila-project/core/pull/477))
- Crates: `task`, `virtual_file_system`
- Review trigger: The system can enforce application permissions without a hardcoded catalog.

## Context

Xila needed shared application data across user sessions. One user's private data still needed its own directory.

## Decision

Carry a compact application identifier in task metadata. Use it to authorize access to shared application data and provide read-only access to application configuration.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

User permissions alone cannot identify which application a task runs.

## Consequences

This added application identity to executable dispatch and the VFS. The later permission decision removed both uses of the identifier.

## References

- [Pull request 561](https://github.com/xila-project/core/pull/561)
