# 0305. Run builds and checks through mise tasks

- Status: Accepted
- Date: 2026-10-23
- Source: Recorded ([Core #509](https://github.com/xila-project/core/pull/509))
- Crates: all
- Review trigger: A supported host cannot reproduce the validation commands with native mise tasks.

## Context

Core used Cargo Make and a shared development container. Local and hosted
checks need the same commands and tool versions, one task per step (Core #480
principles; migration in Core #509, merged 2026-10-23).

## Decision

Use native mise tasks for local builds and hosted checks. Pin tool versions centrally. Give each task the tools and native package dependencies it needs.

## Impact on the design priorities

RAM, flash memory and runtime processor time were not measured; the change is a
build and check setup change. Task-scoped tools avoid installing build packages
for formatting. The same tasks serve local and hosted runs. Validation: 32 mise
tasks and 25 CI policy tests passed (Core #509).

## Alternatives that were rejected

Keep Cargo Make and the shared development container. The migration replaced both with native package setup and pinned mise tasks.

## Consequences

Check-only tasks can run without the native build packages. Native build tasks need the package manager for the host.

## References

- [Mise migration](https://github.com/xila-project/core/pull/509)
- [CI principles](https://github.com/xila-project/core/issues/480)
- [Shared task definitions](../../mise.toml)
- [Task and tool setup](../../tools/ci/README.md)
