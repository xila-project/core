# 0475. Check the catalogs with the command of the localization library

- Status: Accepted
- Date: 2026-12-30
- Source: Recorded
- Crates: all
- Review trigger: The command cannot express a rule that the catalogs need.

## Context

Core kept a key extractor, a catalog checker, their tests and one migration map per crate in JavaScript. Applications ran a copy of them from the locked Core revision. The library that compiles the catalogs now has a checker, `cargo i18n check`, which reads calls, catalogs and plural rules with the same code as the macros.

## Decision

Check the catalogs with `cargo i18n check`, at the exact version of the `embedded-i18n` crate. Remove the scripts and the migration maps. Add a missing rule to the library, not to a script here. This record supersedes two parts of [0308](0308-stable-translation-identifiers.md): the migration map of each catalog namespace, and the extractor. Keys keep the form of that record.

## Impact on the design priorities

The command runs on the host only and adds nothing to the firmware. It removes the unused catalogs of two crates.

## Alternatives that were rejected

Keep the scripts. A second parser of `t!` calls and a second table of plural categories can disagree with the macros.

Check the JSON layout with Prettier only. The command checks its own layout with no more configuration.

## Consequences

A rule change needs a release of the library. The canonical layout sorts the keys. The command does not count the catalog files. A policy test checks that each `locales/` directory holds the same file names.

## References

- [Catalog checker](https://github.com/AlixANNERAUD/embedded_i18n/blob/main/docs/reference/catalog_checker.md)
