# 0303. Compile translations into the build

- Status: Accepted
- Date: 2026-10-14
- Source: Recorded ([Core #302](https://github.com/xila-project/core/pull/302))
- Crates: all
- Review trigger: A supported target needs to change locale without rebuilding.

## Context

Embedded targets need translated messages without the cost of runtime locale
selection. The work followed the constraint of adding no features that require
runtime overhead (Core #281, 2026-10-13). Changes to catalog files must trigger
a rebuild.

## Decision

Use `embedded-i18n` to select the locale at build time. Check catalog coverage in continuous integration. Keep strictness and fallback settings in each crate manifest.

## Impact on the design priorities

A stripped release probe using the production file system error formatter kept
identical sizes after the tracking change: 283,487 bytes of text, 9,560 bytes of
initialized data and 3,834 bytes of zero-initialized data, Rust 1.99.0 (Core
#302, 2026-10-14; probe evidence, not a whole-firmware size measurement).
Whole-firmware RAM and flash memory were not measured. The tracking change adds
no runtime calls. Strict checks catch missing translations and fail the
required host checks status. Manifest settings keep build policy with each
catalog.

## Alternatives that were rejected

Select the locale at runtime. That would require additional runtime work and storage.

## Consequences

A locale change requires a new build. Core's later migration changed the macros and moved strictness and fallback into crate metadata.

## References

- [Build-time locale selection](https://github.com/xila-project/core/pull/302)
- [No-overhead constraint](https://github.com/xila-project/core/issues/281)
- [Migration to manifest settings](https://github.com/xila-project/core/pull/583)
- [Localization guide](../../tools/localization/README.md)
