# Localization catalogs

Each crate owns a nested JSON catalog in its `locales/` directory. Catalog keys use stable dotted identifiers with lowercase snake_case segments. Keep each crate namespace separate.

Rust translation macros use a static key as their first string argument. The repository extractor in `translation.extractor.mjs` scans Rust tokens and handles `t!`, `translate!`, `translate_args!`, `translate_write!`, `translate_plural!`, `translate_plural_write!`, `translate_select!`, and `translate_select_write!`. It ignores comments, strings, dynamic keys, and unrelated macros.

Add a key in the English catalog and use the same key in the Rust macro. Add the key to every locale catalog in the same pull request. Keep nested object order stable. Preserve placeholders and use only the CLDR plural categories for the locale. Do not translate machine-readable values.

Run `mise run localization:lint` and `node --test translation.extractor.test.mjs tools/localization/catalog.test.mjs`. Run `mise run localization:check` for strict host and guest compilation checks. CI also runs `node tools/localization/check.mjs`.

The checker fails for invalid JSON, non-string values, non-semantic keys, duplicate paths, missing source keys, unused keys, missing or extra nonplural locale keys, placeholder changes, and invalid plural category names. The `strict = true` setting in crate metadata keeps source and nonplural translation checks strict. Locale-specific plural forms can be absent when the locale does not use that category. An explicit `allow_unused` list in a mapping file is required for intentional unused keys.

Descriptions and translator context are not stored in these catalogs. Add context to the pull request description when a key is ambiguous. Historical server descriptions are not available in this repository.
