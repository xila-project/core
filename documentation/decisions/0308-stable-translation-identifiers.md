# 0308. Use stable translation identifiers

- Status: Accepted
- Date: 2026-10-24
- Source: Recorded ([Core #517](https://github.com/xila-project/core/pull/517))
- Crates: all
- Review trigger: An identifier or placeholder change needs to preserve a translation across contexts.

## Context

When English text identifies a translation, a wording change also changes its identifier. Identical English text can have different meanings in different controls.

## Decision

Use dotted identifiers in the form `feature.component.purpose`. Keep the identifier for a wording change. Give different meanings separate identifiers. Keep migration maps per catalog namespace.

## Impact on the design priorities

RAM, flash memory and runtime processor time were not measured. Validation checks that the migration preserves existing translation values. Stable identifiers let authors change wording without renaming every entry.

## Alternatives that were rejected

Continue to key catalogs by the English text. This couples translation identity to wording.

## Consequences

A change in meaning or placeholders can require a new identifier. The extractor must recognize identifiers in Rust macro calls.

## References

- [Translation identifier rules](../../tools/localization/README.md)
- [Migration maps](../../tools/localization/mappings)
