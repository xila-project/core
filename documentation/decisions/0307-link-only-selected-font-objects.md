# 0307. Link only the selected font objects

- Status: Accepted
- Date: 2026-10-24
- Source: Recorded ([Core #508](https://github.com/xila-project/core/pull/508))
- Crates: `xila-graphics`
- Review trigger: A new locale or fallback combination cannot use the existing font variants.

## Context

Loading new catalogs can require different glyph ranges. A locale switch can reuse existing font objects if the build tracks their inputs and outputs.

## Decision

Build and cache the shipped font variants in `OUT_DIR`. Give each generated font a unique symbol and archive member. Select primary and fallback font symbols at build time.

## Impact on the design priorities

Target RAM was not measured. The measured executable linked six of 24 objects. Its bitmap data used 62,234 bytes for English and 222,238 bytes for French with English fallback. Runtime processor time was not measured. Input and output checks prevent the use of stale generated files.

## Alternatives that were rejected

Link all font variants and select fonts at runtime. That would retain font objects for unused locales in the executable.

## Consequences

A locale change can reuse valid generated sources. Catalog and font coverage must use the same fallback settings.

## References

- [Font sources and coverage](../../subsystems/graphics/fonts/README.md)
- [Manifest-based fallback](https://github.com/xila-project/core/pull/583)
