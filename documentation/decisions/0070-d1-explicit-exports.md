# 0070. Expose domain modules and explicit crate-root types

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Pull request 941](https://github.com/xila-project/core/pull/941))
- Crates: all
- Review trigger: An external contract needs an additional stable export path.

## Context

Flattened export lists hide where a symbol belongs. Re-exporting another crate's types also creates extra public paths.

## Decision

Expose domains through named modules. Re-export only selected central types from crate roots. Restrict wildcard exports to generated code. Keep facade exports and hidden macro helpers as explicit exceptions.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Flattening every domain hides the origin of names and makes it harder to identify unintended public items.

## Consequences

The migration can expose outdated import paths. The first crates use lints to identify unreachable public items and wildcard imports.

## References

- [Pull request 930](https://github.com/xila-project/core/pull/930)
- [Pull request 939](https://github.com/xila-project/core/pull/939)
- [Pull request 940](https://github.com/xila-project/core/pull/940)
