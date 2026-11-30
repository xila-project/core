# 0301. Use an external localization library

- Status: Accepted
- Date: 2026-07-09
- Source: Recorded ([Core #235](https://github.com/xila-project/core/pull/235))
- Crates: all
- Review trigger: The library can no longer build for a supported target or cover a required catalog format.

## Context

Core kept translation macros in an internal crate. The request to move that
responsibility to a separate repository is Core #234 (2026-07-09), and the
migration to the external, maintained crate is Core #235 (merged 2026-07-09).

## Decision

Use `embedded-i18n` for translation macros. Remove the internal localization crate and update consumers to use the external interface.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. Consolidating the macros leaves one localization implementation to maintain.

## Alternatives that were rejected

Keep the translation macros inside Core. This would retain an internal implementation after the same responsibility moved to a separate repository.

## Consequences

Core's catalogs and builds follow the external library's macro and catalog interfaces. Later changes add strict coverage checks and build-time locale tracking.

## References

- [Request to move the localization crate](https://github.com/xila-project/core/issues/234)
- [Migration to the external crate](https://github.com/xila-project/core/pull/235)
- [Build-time translation checks](0303-compile-translations-into-the-build.md)
