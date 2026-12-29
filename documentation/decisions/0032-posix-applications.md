# 0032. Use user and group permissions for application state

- Status: Accepted
- Date: 2026-11-02
- Source: Recorded ([Pull request 561](https://github.com/xila-project/core/pull/561))
- Crates: `task`, `users`, `virtual_file_system`
- Review trigger: Applications with the same user identity require separate write access.

## Context

A hardcoded application identifier catalog made the kernel responsible for identifying application bundles. Its VFS bypass added a second permission rule. That design (0020, 2026-10-20; [Issue 255](https://github.com/xila-project/core/issues/255), [pull request 477](https://github.com/xila-project/core/pull/477)) used `/data/applications`, read-only `/configuration/applications`, and private `/users/<uid>/applications/<id>` with mode 0700.

## Decision

Supersedes 0020.

Remove application identifiers from task metadata and from VFS authorization. Use normal user, group and other permissions for application paths. Keep private per-user directories.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

An application-specific path bypass ties the kernel to a catalog. It also makes the ordinary permission bits insufficient to explain access.

## Consequences

Tasks with the same user identity share its access. POSIX permissions do not isolate two applications that run under the same user ([pull request 561](https://github.com/xila-project/core/pull/561), merged 2026-11-02). A system service must provision any shared writable state with the correct owner, group and mode.

## References

- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
- [Pull request 477](https://github.com/xila-project/core/pull/477)
- 0020. Authorize shared state through application identities (superseded by 0032; see the index)
