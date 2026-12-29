# 0082. Use Montserrat as the single UI font

- Status: Accepted
- Date: 2026-10-17
- Source: Recorded ([Core #420](https://github.com/xila-project/core/pull/420), [brand #1](https://github.com/xila-project/brand/pull/1), [AGENTS.md](../../AGENTS.md))
- Crates: `graphics`
- Review trigger: A task explicitly needs another typeface or weight, or a target cannot hold the Montserrat subsets in its flash budget.

## Context

The user interface needs one typeface on every surface: LVGL widgets, the browser shell and the repository artwork. The brand repository defines the Xila visual identity; identity version 1.1.0 replaced the provisional DejaVu lockups, and Core pins the brand revision `a7f0b4441c2328935d92970a585cdfe999f0537e` ([Core #420](https://github.com/xila-project/core/pull/420), 2026-10-17). No bitmap weights or font data were added to MCU runtime tables.

## Decision

Use Montserrat everywhere. Embed only the Regular 400 glyph subsets for LVGL UI text, plus the Unscii terminal font. Use SemiBold 600 for web headings and Bold 700 for the wordmark as deployment assets, not as MCU font tables. Pin the brand repository revision when assets change. Record the identity in `AGENTS.md`.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: one family with compile-time locale subsets; unselected font objects stay out of the executable. Not measured per locale.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: one font everywhere instead of per-component choices.

## Alternatives that were rejected

A second typeface for web or headings: rejected because one family keeps the identity consistent and the embedded tables small. The provisional DejaVu lockups were replaced by the brand identity.

## Consequences

Font work keeps the brand subsets and the Unscii terminal font unless a task explicitly needs more weights. See 0024 (superseded by [0356](0356-alphabet-glyph-sets.md)) for how the selected variants were linked.

## References

- [Core #420](https://github.com/xila-project/core/pull/420)
- [brand #1: unify Xila typography around Montserrat](https://github.com/xila-project/brand/pull/1)
- [Brand commit `a7f0b444`](https://github.com/xila-project/brand/commit/a7f0b4441c2328935d92970a585cdfe999f0537e)
- [Visual identity in AGENTS.md](../../AGENTS.md)
- [`subsystems/graphics/fonts/README.md`](../../subsystems/graphics/fonts/README.md)
- 0024. Link only the selected font variants (superseded by 0356; see the index)
