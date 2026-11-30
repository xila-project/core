# 0330. Inherit Core's workspace lint levels

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Core #930](https://github.com/xila-project/core/pull/930))
- Crates: all
- Review trigger: The workspace can raise a staged lint or Cargo changes its lint inheritance rules.

## Context

Core needs consistent lint settings across members while it changes existing
imports and module layouts. The standalone software development kit also builds
outside Core. The first table (Core #930, merged 2026-11-28) sets
`unreachable_pub`, `clippy::wildcard_imports` and `clippy::mod_module_files` to
allow, inherited by 43 workspace members; `xila-sys` is a 44th member that does
not inherit because the SDK archive ships its manifest with an empty workspace
table, and the archived `xila-version` manifest omits the inherited table so
the Rust SDK builds outside the Core workspace.

## Decision

Set common lint levels in `Cargo.toml`. Let members inherit them. Use crate-level attributes for staged changes. Keep manifests distributed outside Core independent of that lint table.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. Lint inheritance gives the workspace one default. Standalone builds can check their manifests without the Core root.

## Alternatives that were rejected

Repeat a lint table in each member. Per-member copies can diverge during the
migration, and a member that inherits cannot add its own `[lints]` table; it
must raise a level with a crate root attribute (Core #930).

## Consequences

The first table allowed all three new lints. Core #938 (merged 2026-11-28) moved
26 module files from `name/mod.rs` to `name.rs` and raised
`clippy::mod_module_files` to a warning.

## References

- [Workspace lint inheritance](https://github.com/xila-project/core/pull/930)
- [Workspace lint table](../../Cargo.toml)
- [Module layout migration](https://github.com/xila-project/core/pull/938)
