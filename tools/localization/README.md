# Localization catalogs

Each crate owns a nested JSON catalog in its `locales/` directory. Catalog keys use stable dotted identifiers with lowercase snake_case segments. Keep each crate namespace separate.

Rust translation macros use a static key as their first string argument. The repository extractor in `translation.extractor.mjs` scans Rust tokens and handles `t!`, `translate!`, `translate_args!`, `translate_write!`, `translate_plural!`, `translate_plural_write!`, `translate_select!`, and `translate_select_write!`. It ignores comments, strings, dynamic keys, and unrelated macros.

Add a key in the English catalog and use the same key in the Rust macro. Add the key to every locale catalog in the same pull request. Keep nested object order stable. Preserve placeholders and use only the CLDR plural categories for the locale. Do not translate machine-readable values.

Run `mise run localization:lint` and `node --test translation.extractor.test.mjs tools/localization/catalog.test.mjs`. Run `mise run localization:check` for strict host and guest compilation checks. CI also runs `node tools/localization/check.mjs`.

The checker fails for invalid JSON, non-string values, non-semantic keys, duplicate paths, missing source keys, unused keys, missing or extra keys, placeholder changes, and invalid plural categories. It also fails for a `fr.json` value that does not obey the French typography rules of `frenchTypographyIssues` in `catalog.mjs`. A plural message is a source key with more than one CLDR category sibling. Each locale must contain exactly the required categories from `embedded-i18n-macros` 0.2.0. The `{count}` placeholder must match the English `other` form. A translation may omit `{count}` when its grammar supplies the number, but it must keep every other placeholder and cannot rename it. A key such as `errors.other` remains an ordinary key when its parent is not a plural message. The `strict = true` setting in crate metadata keeps source and nonplural translation checks strict. An explicit `allow_unused` list in a mapping file is required for intentional unused keys.

The checker reads the repository in the current directory, so another repository with the same layout can run this copy. It needs `translation.extractor.mjs` from this repository, which the checker imports from its own location. A repository whose guest tests read catalog keys lists these tests in `tools/localization/guest_ui_tests.json`:

```json
[
  {
    "application": "clock",
    "file": "executables/wasm/tests/clock.rs",
    "calls": "\\btext\\(\\s*\"([^\"]+)\"\\s*\\)"
  }
]
```

`calls` is a JavaScript regular expression whose first group is the catalog key.

Descriptions and translator context are not stored in these catalogs. Add context to the pull request description when a key is ambiguous. Historical server descriptions are not available in this repository.
