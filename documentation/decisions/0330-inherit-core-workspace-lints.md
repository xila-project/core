# 0330. Inherit Core's workspace lint levels

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Core #930](https://github.com/xila-project/core/pull/930))
- Crates: all
- Review trigger: The workspace can raise a staged lint or Cargo changes its lint inheritance rules.

## Context

Core needs consistent lint settings across members while it changes existing imports and module layouts. The standalone software development kit also builds outside Core.

## Decision

Set common lint levels in `Cargo.toml`. Let members inherit them. Use crate-level attributes for staged changes. Keep manifests distributed outside Core independent of that lint table.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. Lint inheritance gives the workspace one default. Standalone builds can check their manifests without the Core root.

## Alternatives that were rejected

Repeat a lint table in each member. Per-member copies can diverge during the migration.

## Consequences

The first table allowed all three new lints. Core later raised `clippy::mod_module_files` to a warning after renaming module files.

## References

- [Workspace lint table](../../Cargo.toml)
- [Module layout migration](https://github.com/xila-project/core/pull/938)
