# Localization catalogs

Each crate that shows text owns nested JSON catalogs in its `locales/` directory, one for each locale. Keep each crate namespace separate.

Use a static key as the first argument of `t!`. Keys are dotted identifiers with lowercase snake_case segments. Add a key to the English catalog and to every other locale catalog in the same pull request. Preserve placeholders. Do not translate machine-readable values.

`mise run localization:lint` runs `cargo i18n check` of [embedded-i18n](https://github.com/AlixANNERAUD/embedded_i18n), at the version of the crate that Core uses. Its [reference](https://github.com/AlixANNERAUD/embedded_i18n/blob/main/docs/reference/catalog_checker.md) lists each rule. Core also enables the key style and French typography checks, and fails on each warning.

After a change of a catalog, `mise run localization:lint` can report `noncanonical`. Then write the canonical layout with sorted keys:

```sh
mise run localization:lint -- --fix
```

A key that only another crate uses needs an entry in `unused-allow-list` of `[package.metadata.i18n]`.

Run `mise run localization:check` for strict host and guest compilation checks.

Descriptions and translator context are not stored in these catalogs. Add context to the pull request description when a key is ambiguous. Historical server descriptions are not available in this repository.
