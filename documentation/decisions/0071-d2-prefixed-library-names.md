# 0071. Prefix Core library names with xila

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded (maintainer decision of 2026-11-28, structure audit item D2; [Pull request 941](https://github.com/xila-project/core/pull/941) begins the export migration)
- Crates: all
- Review trigger: A required tool or package cannot link a prefixed library name.

## Context

Short names such as `log` and `time` can collide with external library names. A consistent prefix also identifies Core dependencies in compiler output. Core package names already use the `xila-` prefix; library target names still use the short form, and the rename applies after the export migration.

## Decision

Use `xila_<name>` for Core library names. Preserve the facade's logical paths such as `xila::log`. Apply the library renames after the export changes.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Renaming only the two known collisions would leave an inconsistent naming rule.

## Consequences

The approved structure audit records this choice. The cited pull request begins the export migration. The current manifests still retain short library names.

## References

- [Issue 547](https://github.com/xila-project/core/issues/547)
- [Pull request 549](https://github.com/xila-project/core/pull/549)
- [Issue 25](https://github.com/xila-project/workspace/issues/25)
- [`Cargo.toml`](../../Cargo.toml)
- [`core/src/lib.rs`](../../core/src/lib.rs)
