# 0020. Authorize shared state through application identities

- Status: Superseded by 0032
- Date: 2026-10-20
- Source: Recorded ([Pull request 477](https://github.com/xila-project/core/pull/477))
- Crates: `task`, `virtual_file_system`
- Review trigger: The system can enforce application permissions without a hardcoded catalog.

## Context

Xila needed shared application data across user sessions. One user's private data still needed its own directory. [Issue 255](https://github.com/xila-project/core/issues/255) (2026-10-12) and [pull request 477](https://github.com/xila-project/core/pull/477) (2026-10-20) record the hierarchy that motivated this: shared application data under `/data/applications`, read-only shared configuration under `/configuration/applications`, and private per-user data under `/users/<uid>/applications/<id>` with mode 0700.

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

This added application identity to executable dispatch and the VFS. [Pull request 561](https://github.com/xila-project/core/pull/561) (merged 2026-11-02) removed the application identifier from task metadata, executable dispatch and the VFS, and replaced it with POSIX permissions. That pull request records the caveat: POSIX permissions isolate users and groups, not applications that share one user identifier.

## References

- [Issue 255](https://github.com/xila-project/core/issues/255)
- [Pull request 561](https://github.com/xila-project/core/pull/561)
