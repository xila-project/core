# 0308. Use stable translation identifiers

- Status: Accepted. [0475](0475-check-the-catalogs-with-the-library-command.md) supersedes the migration maps and the extractor.
- Date: 2026-10-24
- Source: Recorded ([Core #517](https://github.com/xila-project/core/pull/517))
- Crates: all
- Review trigger: An identifier or placeholder change needs to preserve a translation across contexts.

## Context

When English text identifies a translation, a wording change also changes its identifier. Identical English text can have different meanings in different controls.

## Decision

Use dotted identifiers in the form `feature.component.purpose`. Keep the identifier for a wording change. Give different meanings separate identifiers. Keep migration maps per catalog namespace.

## Impact on the design priorities

RAM, flash memory and runtime processor time were not measured. The migration
converted the 20 non-empty crate namespaces and preserved the existing
translation values in eight locales (`en`, `fr`, `de`, `es`, `it`, `pl`,
`pt-BR`, `zh-CN`), checked against the baseline `9a711cd4` with per-namespace
mapping manifests (Core #517, 2026-10-24). Stable identifiers let authors change
wording without renaming every entry.

## Alternatives that were rejected

Continue to key catalogs by the English text. This couples translation identity to wording.

## Consequences

A change in meaning or placeholders can require a new identifier. The extractor must recognize identifiers in Rust macro calls.

## References

- [Identifier migration](https://github.com/xila-project/core/pull/517)
- [Translation identifier rules](../../tools/localization/README.md)
- Decision [0475](0475-check-the-catalogs-with-the-library-command.md) removes the migration maps.
