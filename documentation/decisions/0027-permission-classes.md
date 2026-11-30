# 0027. Select one permission class for each access check

- Status: Accepted
- Date: 2026-10-25
- Source: Recorded ([Pull request 523](https://github.com/xila-project/core/pull/523))
- Crates: `users`, `virtual_file_system`
- Review trigger: The VFS adds a new permission class or ownership policy.

## Context

An owner or group denial could fall through to another class with broader permissions.

## Decision

Use owner permissions when the caller owns the file. Otherwise use group permissions for a matching group, and use other permissions for remaining callers. Limit ownership changes to root.

## Impact on the design priorities

- RAM: [pull request 523](https://github.com/xila-project/core/pull/523) adds no handle layout change and no hot-path allocation (stated in the pull request body, 2026-10-25).
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Combining permissions across classes lets a broader class override an explicit denial. [Pull request 523](https://github.com/xila-project/core/pull/523) also records the defect that motivated this: an owner or group denial could fall through to a more permissive class, and path-based ownership changes let owners assign arbitrary identifiers.

## Consequences

Owners or root can change mode permissions. A file's read and write permissions remain separate from its metadata authorization.

## References

- [Issue 521](https://github.com/xila-project/core/issues/521)
- [`subsystems/virtual_file_system/README.md`](../../subsystems/virtual_file_system/README.md)
