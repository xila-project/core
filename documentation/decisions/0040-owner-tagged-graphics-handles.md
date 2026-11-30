# 0040. Encode the client owner in graphics handles

- Status: Superseded by 0042
- Date: 2026-11-13
- Source: Recorded ([Pull request 626](https://github.com/xila-project/core/pull/626))
- Crates: `graphics`
- Review trigger: A measured reuse rate exhausts the owner-tagged handle generation too quickly.

## Context

Core wanted compact graphics handles that the host could associate with their owners.

## Decision

Encode the owner in the handle registry. Use the owner during object lookup and cleanup.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A large map per client used more RAM for guest-visible objects.

## Consequences

The owner field reduced the generation range for stale-handle detection from the full 16 bits: stale-handle detection dropped from 65,536 slot reuses to 4,096, and the per-client table cost about 4 bytes per object in host memory ([pull request 627](https://github.com/xila-project/core/pull/627), 2026-11-15). The later design keeps the full generation and tracks client membership separately.

## References

- [Pull request 627](https://github.com/xila-project/core/pull/627)
- [Issue 617](https://github.com/xila-project/core/issues/617)
