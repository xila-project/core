# Embedded fonts

Montserrat Regular supplies proportional Latin and Cyrillic text at
10/14/18/28px, and Unscii supplies terminal text at 8/16px. Font Awesome
supplies UI icons. The build rasterizes only the glyph set of the build; see
[Glyph sets](../README.md#glyph-sets).

## Terminal font (Unscii)

`unscii-16.woff` is the unmodified Unscii 2.1 font from the
[official Viznut repository](https://github.com/viznut/unscii), commit
`257b4dfeb50651510fe8b9cf4f151a148a4490e4`.

- Asset: [fontfiles/unscii-16.woff](https://raw.githubusercontent.com/viznut/unscii/257b4dfeb50651510fe8b9cf4f151a148a4490e4/fontfiles/unscii-16.woff).
- SHA-256: `8b8144a243c0128f7a6c5b0a387497a39a5574f1881c02d141306a30c2cee06f`
- License: Public Domain / CC0, see `Unscii-NOTICE.txt`.

The upstream build uses `unscii-16.hex` for this variant. Only the separate
`unscii-16-full` variant merges the Fixedsys Excelsior and GNU Unifont fill.
Core uses the plain variant for every terminal font and checks its digest before
generation. The removed fill includes U+01A4, U+01B4 and U+01F1-U+01F3, which
no glyph set selects. The [glyph sets](../README.md#glyph-sets) section
lists the requested glyphs that Unscii lacks.

## Glyph coverage

A source font can lack a requested character. `lv_font_conv` then drops the
character without a message. The font pipeline test (`mise run test:fonts`)
generates the medium proportional font and the medium terminal font of each
locale that has a Core catalog. It reports each character of a Core catalog
string or date name that a font does not hold, with the string. It does not read
the catalogs under `XILA_FONT_CATALOG_ROOTS`.

## Simplified Chinese

`SourceHanSansSC-Regular.otf` is the unmodified Source Han Sans SC Regular 2.005
font from Adobe's [Source Han Sans](https://github.com/adobe-fonts/source-han-sans)
release branch, commit `a4f7cf94edfb9d7ffbdfc4841de276358bd7e0f2`, path
`OTF/SimplifiedChinese/SourceHanSansSC-Regular.otf`.

- SHA-256: `f1d8611151880c6c336aabeac4640ef434fa13cbfbf1ffe82d0a71b2a5637256`
- License: SIL OFL 1.1, retained in `SourceHanSans-LICENSE.txt`.
- The build never downloads fonts. The full OTF is a build input, not a runtime
  asset or a file copied into the filesystem image.

For `zh-CN` (or `zh`), `../build/catalogs.rs` gathers the distinct characters in
translation **values**, including plural entries, across the application,
library and subsystem catalogs, plus the localized date and time names from
`embedded_i18n::date_time_locale` (months, weekdays, AM/PM periods, and date/time
formats). The selected locale, its base language and the configured
comma-separated fallbacks contribute characters. Cargo watches the locale directories
and crates without catalogs so edits and new namespaces regenerate the fonts.
Only the used Chinese characters and punctuation are merged from Source Han Sans SC
into both the proportional font tables (retaining Montserrat for Latin glyphs and
metrics) and the 8/16px terminal font tables (retaining Unscii for ASCII and
Latin, with full-width 2x monospace advance for CJK cells).

For the initial 450-entry Chinese catalogs (411 distinct non-ASCII characters),
the six native font objects total 404,970 bytes of text/data, compared with
70,338 bytes for English (`size -t libfont_assets.a`, native debug build).
These are object-section sizes, not measured MCU flash or peak runtime RAM;
target-specific linking and validation are still necessary.

`embedded-i18n` 0.1.3 already recognizes `zh-CN`, but its generic ranges include
all of `U+4E00-U+9FFF` and omit Chinese punctuation. Catalog subsetting avoids
that full-range cost and includes punctuation such as `。` and `：`. Arbitrary
Chinese text outside the catalogs is not guaranteed to have a glyph. This is
compile-time localization, not runtime language switching; other locales retain
their existing generation path.

Check extraction and actual LVGL glyph lookup:

```sh
cargo test --manifest-path subsystems/graphics/tests/font_pipeline/Cargo.toml
EMBEDDED_I18N_LOCALE=zh-CN \
  CARGO_TARGET_DIR="$PWD/target/localization/zh-CN" \
  cargo test --manifest-path subsystems/graphics/tests/font_link/Cargo.toml
EMBEDDED_I18N_LOCALE=zh-CN \
  CARGO_TARGET_DIR=target/localization/zh-CN mise run localization:check
```

Chinese catalogs cover all current English namespaces, using the Chinese CLDR
`other` plural category. Native-speaker terminology review and embedded-target
flash/readability validation are still required before treating this as a
reviewed language release. Do not add Chinese to release/deployment bundles
solely because compilation passes. Build guest applications, host and seed image
with the same locale and use an independent disk fixture.

Each build generates and archives the fonts of its glyph set only. The
generated sources are cached in `OUT_DIR` under a digest of the glyph set, so
a switch back to an earlier locale reuses them. For Chinese, the selected
characters and font contents participate in the cache key. Locale builds may
share `CARGO_TARGET_DIR=target/localization`; only `lv_font_conv` runs
JavaScript, never catalog discovery.

## Japanese builds

Run `bash tools/localization/fetch-japanese-font.sh` from Core before a Japanese
build. This explicit setup downloads and verifies the public Source Han Sans JP
2.005 subset; font generation itself stays offline. Consumer builds may set
`XILA_JAPANESE_FONT_PATH` to the downloaded font. Only catalog and localized
date/time glyphs are rasterized, including kana, and the terminal also uses the
JP source for those glyphs.

Japanese catalogs and font support were carried forward from companion revision
`c656f83b6cfd019ed469332182166bdaf6188ca9`; catalog placeholders now use named arguments
for embedded-i18n 0.2.0. Japanese wording is preserved.
