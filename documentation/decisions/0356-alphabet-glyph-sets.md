# 0356. Build the fonts for the alphabets of the board

- Status: Accepted. Supersedes 0024.
- Date: 2026-12-07
- Source: [Core #1098](https://github.com/xila-project/core/issues/1098), [Core #1100](https://github.com/xila-project/core/issues/1100)
- Crates: `xila-graphics`, `xila`
- Review trigger: A shipped language needs letters outside its alphabet table, a board needs a script that Montserrat does not have, or the glyph bit depth changes ([Core #1101](https://github.com/xila-project/core/issues/1101)).

## Context

The font build took the glyph ranges of a locale from
`embedded_i18n::get_locale_ranges`, which returns whole Unicode blocks. A
French build generated 500 text glyphs in each of the six fonts, but French
needs about 40 characters outside ASCII. The build also generated and archived
the fonts of four range variants in every build, and Rust selected one
variant through symbols with a variant suffix.

Two characters of the catalogs, U+2026 HORIZONTAL ELLIPSIS (all locales) and
U+2013 EN DASH (Italian and Polish), were in no generated range.

LVGL also linked its built-in Montserrat 14, because `lv_conf.h` named it as
`LV_FONT_DEFAULT`. That font has no accented letters.

## Decision

The glyph set of a build is the union of:

- printable ASCII and a shared punctuation set (no-break space, `« » ° ‘ ’ ‚ “ ” „ • … €`, U+2013 and U+2014 (dashes));
- the alphabet of the selected locale and of each fallback locale;
- the alphabet of each enabled Cargo feature `glyphs_french`,
  `glyphs_german`, `glyphs_spanish`, `glyphs_italian`, `glyphs_portuguese`,
  `glyphs_polish` and `glyphs_cyrillic` (`graphics_glyphs_*` in `xila`);
- the characters of the selected catalogs and of the localized date and
  time names.

An alphabet is the main exemplar characters of a language (Unicode CLDR),
upper and lower case, plus the signs of its typography. The table is in
`subsystems/graphics/build/fonts.rs`. Locales without an alphabet table keep
the `embedded-i18n` blocks. Chinese and Japanese keep the catalog subset from
Source Han Sans: no alphabet of these scripts is small enough for a feature.

The locale selects its own alphabet, so a localized image cannot miss its
letters. A board enables a feature only for text outside the locale, such
as file names or network names in another language.

Each build generates and archives only the six fonts of its glyph set, under
fixed symbol names (`xila_font_medium`). The generated sources are cached
in `OUT_DIR` under a digest of the glyph set. `include/lv_conf.h` declares
`xila_font_medium` as `LV_FONT_DEFAULT` and turns off the LVGL built-in
Montserrat 14.

A character outside the glyph set shows the LVGL placeholder rectangle
(`LV_USE_FONT_PLACEHOLDER`). It never stops the system.

## Impact on the design priorities

Measured on 2026-12-07 with the linked Core size probe
(`thumbv7em-none-eabihf`, profile `release-embedded`, feature set
`graphics`, Rust 1.97.0, Clang 22.1.8) on the author machine. Before: Core
`889c0b2b`. Flash is `.text + .rodata + .data`; the difference of the
feature rows is against English before this change.

| Build | `.rodata` before | `.rodata` after | Flash before | Flash after | Flash difference |
|---|---:|---:|---:|---:|---:|
| English | 101,568 | 89,820 | 776,748 | 765,272 | -11,476 |
| French | 277,060 | 104,896 | 952,248 | 780,524 | -171,724 |
| English, the six Latin features | | 122,804 | | 798,272 | +21,524 |
| English, all seven features | | 161,712 | | 837,164 | +60,416 |

- RAM: no change. `.data` and `.bss` stay at 240 and 1,012 bytes.
- Flash memory: English loses the 14,089 bytes of the built-in Montserrat 14
  and adds 12 characters to the shared punctuation set. French uses 32 letters
  instead of the Latin-1 Supplement and Latin Extended-A and B blocks. The
  six Latin features cost 32,984 bytes of `.rodata` over English, and
  Cyrillic another 38,908 bytes.
- CPU time: no change at run time. Each build compiles 6 font objects
  instead of 24. A switch to a new glyph set runs the converter for 6 fonts.
  Before this change, [pull request 508](https://github.com/xila-project/core/pull/508)
  (2026-10-24, host build) measured 62,234 bitmap bytes linked for English
  with English fallback and 222,238 bitmap bytes with French coverage across
  24 archive objects with 6 fonts linked (0024).
- Security and stability: missing glyphs draw a placeholder; no new code runs
  on the device.
- Maintainability: one alphabet table to keep complete. A test checks that the
  alphabets cover the Core catalogs and the date names, and that every
  alphabet feature is declared and forwarded.

## Alternatives that were rejected

- Glyph sets from the catalogs only (75,236 bytes for French in the
  measurement of #1098): Core cannot see the catalogs of Applications or of
  third-party packages, and user data in the language needs the whole
  alphabet.
- Script features with whole Unicode blocks (Latin-1, Latin Extended-A):
  most of the cost of the old build, for letters that no shipped language
  uses.
- One Western European set for all Latin locales: every locale pays for the
  letters of the others. Boards that need it enable the six features.
- Keep the four archived variants: with alphabets and features, the number of
  variants grows with each combination, and every build would compile them all.
- Set `LV_FONT_DEFAULT` from each consumer build: the three `lv_conf.h`
  copies would depend on the flags of each build.

## Consequences

A replacement `lv_conf.h` (Platforms, Applications) must set
`LV_USE_CUSTOM_FONT_DEFAULT 1`, declare `xila_font_medium` and turn off
`LV_FONT_MONTSERRAT_14`, or it keeps the 14 KB duplicate. A foreign name
with a letter outside the glyph set shows placeholders. Unscii also lacks
low quotation marks and some Cyrillic glyphs. The
[graphics README](../../subsystems/graphics/README.md#glyph-sets) lists the
missing glyphs.

## References

- [Core #1098: Latin glyph sets](https://github.com/xila-project/core/issues/1098)
- [Core #1100: duplicate built-in Montserrat 14](https://github.com/xila-project/core/issues/1100)
- [Core #1101: glyph bit depth and font sizes](https://github.com/xila-project/core/issues/1101)
- [Core #443: font coverage for each locale](https://github.com/xila-project/core/issues/443)
- [workspace#32: optional features](https://github.com/xila-project/workspace/issues/32)
- 0024. Link only the selected font variants (superseded by 0356; see the index)
- [0082. Use Montserrat as the single UI font](0082-montserrat-single-ui-font.md)
- [`subsystems/graphics/README.md`](../../subsystems/graphics/README.md#glyph-sets)
