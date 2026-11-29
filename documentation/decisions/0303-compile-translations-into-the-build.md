# 0303. Compile translations into the build

- Status: Accepted
- Date: 2026-10-14
- Source: Recorded ([Core #302](https://github.com/xila-project/core/pull/302))
- Crates: all
- Review trigger: A supported target needs to change locale without rebuilding.

## Context

Embedded targets need translated messages without the cost of runtime locale selection. Changes to catalog files must trigger a rebuild.

## Decision

Use `embedded-i18n` to select the locale at build time. Check catalog coverage in continuous integration. Keep strictness and fallback settings in each crate manifest.

## Impact on the design priorities

A release probe kept identical text, initialized data and zero-initialized data sizes after the tracking change. Whole-firmware RAM and flash memory were not measured. The tracking change adds no runtime calls. Strict checks catch missing translations. Manifest settings keep build policy with each catalog.

## Alternatives that were rejected

Select the locale at runtime. That would require additional runtime work and storage.

## Consequences

A locale change requires a new build. Core's later migration changed the macros and moved strictness and fallback into crate metadata.

## References

- [Migration to manifest settings](https://github.com/xila-project/core/pull/583)
- [Localization guide](../../tools/localization/README.md)
