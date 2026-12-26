#[path = "../../../build/cache.rs"]
pub mod cache;
#[path = "../../../build/catalogs.rs"]
pub mod catalogs;
#[path = "../../../build/config.rs"]
pub mod config;
#[path = "../../../build/fonts.rs"]
pub mod fonts;
#[path = "../../../build/generate.rs"]
pub mod generate;
#[path = "../../../build/keyboard.rs"]
pub mod keyboard;

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only test tool uses std atomics"
)]
mod cache_tests;

#[cfg(test)]
mod coverage_tests;

#[cfg(test)]
mod tests {
    use super::fonts::{ALPHABETS, effective_ranges, feature_alphabets, with_characters};

    #[test]
    fn cache_digest_retains_sha256_hex_encoding() {
        assert_eq!(
            super::cache::digest(&[b"abc"]),
            "c3494ca1a2cf8eeb8a11ded316fb55b83c3bbbedb6313cd50415251e5d09e12f"
        );
    }

    fn contains(ranges: &[std::ops::Range<u32>], character: char) -> bool {
        ranges
            .iter()
            .any(|range| range.contains(&u32::from(character)))
    }

    fn glyph_count(ranges: &[std::ops::Range<u32>]) -> u32 {
        ranges.iter().map(|range| range.end - range.start).sum()
    }

    const SHIPPED_LOCALES: &[&str] = &["en", "fr", "es", "de", "pt-BR", "it", "pl"];

    #[test]
    fn english_is_ascii_and_the_shared_punctuation() {
        let english = effective_ranges("en", "en", &[]).unwrap();
        assert_eq!(english[0], 0x20..0x7f);
        for character in "\u{a0}«°»\u{2013}\u{2014}‘’‚“”„•…€".chars() {
            assert!(contains(&english, character), "missing {character:?}");
        }
        assert_eq!(glyph_count(&english), 95 + 15);
        assert!(!contains(&english, 'é'));
    }

    #[test]
    fn locales_use_their_alphabet_and_not_whole_blocks() {
        let french = effective_ranges("fr", "en", &[]).unwrap();
        for character in "àâæçéèêëîïôœùûüÿÀÂÆÇÉÈÊËÎÏÔŒÙÛÜŸ".chars()
        {
            assert!(contains(&french, character), "missing {character:?}");
        }
        // Latin Extended-B and letters of other languages stay out.
        for character in ['\u{1a4}', 'ł', 'ñ', 'ß', 'ж'] {
            assert!(!contains(&french, character), "unexpected {character:?}");
        }
        assert_eq!(glyph_count(&french), 95 + 15 + 32);
        let polish = effective_ranges("pl", "en", &[]).unwrap();
        assert!(contains(&polish, 'ł') && contains(&polish, 'Ż') && !contains(&polish, 'é'));
    }

    #[test]
    fn fallback_chains_and_regional_locales_union_coverage() {
        let french = effective_ranges("fr", "en", &[]).unwrap();
        for (locale, fallback) in [("en", "fr"), ("fr-CA", "en"), (" FR_fr ", "en, ,")] {
            assert_eq!(effective_ranges(locale, fallback, &[]).unwrap(), french);
        }
        let both = effective_ranges(" pt_br ", "en, fr", &[]).unwrap();
        assert!(contains(&both, 'ã') && contains(&both, 'œ'));
        assert!(effective_ranges("xx", "en", &[]).is_err());
        assert!(effective_ranges("en", "xx", &[]).is_err());
    }

    #[test]
    fn features_add_alphabets_to_any_locale() {
        let alphabets = feature_alphabets(["glyphs_german", "glyphs_cyrillic"]).unwrap();
        let ranges = effective_ranges("fr", "en", &alphabets).unwrap();
        for character in ['é', 'ß', 'Ü', 'ж', 'Ё', 'ґ', '№'] {
            assert!(contains(&ranges, character), "missing {character:?}");
        }
        assert!(!contains(&ranges, 'ł'));
        assert!(feature_alphabets(["glyphs_klingon"]).is_err());
    }

    #[test]
    fn locales_without_an_alphabet_keep_the_embedded_i18n_blocks() {
        assert!(contains(&effective_ranges("ru", "en", &[]).unwrap(), 'ж'));
        let dutch = effective_ranges("nl", "en", &[]).unwrap();
        assert!(dutch.contains(&(0xa0..0x100)));
        let chinese = effective_ranges("zh-CN", "en", &[]).unwrap();
        assert!(contains(&chinese, '中'));
    }

    #[test]
    fn catalog_characters_extend_the_glyph_set() {
        let english = effective_ranges("en", "en", &[]).unwrap();
        let extended = with_characters(&english, "→é");
        assert!(contains(&extended, '→') && contains(&extended, 'é'));
        assert_eq!(glyph_count(&extended), glyph_count(&english) + 2);
        assert_eq!(with_characters(&english, "…a"), english);
    }

    #[test]
    fn alphabets_cover_the_core_catalogs_and_date_names() {
        // The build adds catalog characters anyway. This test keeps the
        // alphabet tables complete for text outside the Core catalogs.
        let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
        for locale in SHIPPED_LOCALES {
            let ranges = effective_ranges(locale, "en", &[]).unwrap();
            let mut symbols = super::catalogs::collect(&core, &[locale]).unwrap();
            super::catalogs::extend_with_date_time(&mut symbols, &[locale]);
            for character in symbols.other.chars() {
                assert!(
                    contains(&ranges, character),
                    "the {locale} alphabet misses {character:?} (U+{:04X})",
                    u32::from(character)
                );
            }
        }
    }

    #[test]
    fn alphabet_features_are_declared_and_forwarded() {
        let manifest = |path: &str| -> toml::Value {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
            toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
        };
        let graphics = manifest("../../Cargo.toml");
        let facade = manifest("../../../../core/Cargo.toml");
        let declared: Vec<&str> = graphics["features"]
            .as_table()
            .unwrap()
            .keys()
            .map(String::as_str)
            .filter(|feature| feature.starts_with("glyphs_"))
            .collect();
        let mut expected: Vec<&str> = ALPHABETS.iter().map(|alphabet| alphabet.feature).collect();
        expected.sort_unstable();
        let mut declared = declared;
        declared.sort_unstable();
        assert_eq!(declared, expected);
        for feature in expected {
            let forwarded = facade["features"][format!("graphics_{feature}")]
                .as_array()
                .unwrap_or_else(|| panic!("core/Cargo.toml does not forward {feature}"));
            assert!(forwarded.contains(&toml::Value::from(format!("graphics/{feature}"))));
        }
    }

    #[test]
    fn accent_pages_hold_the_letters_of_the_glyph_set() {
        use super::keyboard::{ACCENTS, accents};

        let letters = |characters: &[char]| -> String {
            characters
                .iter()
                .filter(|c| !"€°«»".contains(**c))
                .collect()
        };
        let page = |locale| accents(&effective_ranges(locale, "en", &[]).unwrap());
        assert_eq!(page("en"), None);
        let [lower, upper] = page("fr").unwrap();
        assert_eq!(letters(&lower), "àâæçèéêëîïôœùûüÿ");
        assert_eq!(letters(&upper), "ÀÂÆÇÈÉÊËÎÏÔŒÙÛÜŸ");
        let [lower, upper] = page("de").unwrap();
        // The uppercase form of the sharp s is not in the alphabet.
        assert_eq!(
            (letters(&lower), letters(&upper)),
            ("äößü".into(), "ÄÖßÜ".into())
        );

        for alphabet in ALPHABETS.iter().filter(|a| a.feature != "glyphs_cyrillic") {
            for letter in alphabet.characters.chars().filter(|c| !c.is_uppercase()) {
                assert!(ACCENTS.contains(letter), "no key for {letter:?}");
            }
        }
        // Each key has a glyph, also when the uppercase letter has none.
        let glyphs = with_characters(&effective_ranges("en", "en", &[]).unwrap(), "éñÉ");
        let [lower, upper] = accents(&glyphs).unwrap();
        assert_eq!(
            (letters(&lower), letters(&upper)),
            ("éñ".into(), "Éñ".into())
        );
        assert!(lower.iter().chain(&upper).all(|c| contains(&glyphs, *c)));
    }

    #[test]
    fn the_locale_selects_only_a_keyboard_layout_of_the_build() {
        use super::keyboard::default_layout;

        assert_eq!(default_layout("fr", true, true), "Azerty");
        assert_eq!(default_layout(" DE_at ", true, true), "Qwertz");
        assert_eq!(default_layout("fr", false, true), "Qwerty");
        assert_eq!(default_layout("de", true, false), "Qwerty");
        assert_eq!(default_layout("en", true, true), "Qwerty");
    }

    #[test]
    fn only_ascii_is_a_converter_range() {
        let alphabets = feature_alphabets(["glyphs_cyrillic"]).unwrap();
        let ranges = effective_ranges("fr", "en", &alphabets).unwrap();
        let arguments: Vec<String> = super::generate::glyph_arguments(&ranges)
            .into_iter()
            .map(|argument| argument.into_string().unwrap())
            .collect();
        assert_eq!(arguments.len(), 4);
        assert_eq!(arguments[..2], ["-r", "32-126"]);
        assert_eq!(arguments[2], "--symbols");
        // Unscii has no U+0490: as a range, the converter would reject it.
        for character in ['é', '…', 'ж', 'Ґ'] {
            assert!(arguments[3].contains(character), "missing {character:?}");
        }
        assert!(!arguments[3].contains('A'));
    }

    #[test]
    fn variant_directories_are_short_and_distinct() {
        let english = effective_ranges("en", "en", &[]).unwrap();
        let french = effective_ranges("fr", "en", &[]).unwrap();
        let id = super::generate::variant_id(&english);
        assert_eq!(id.len(), 17);
        assert_eq!(id, super::generate::variant_id(&english));
        assert_ne!(id, super::generate::variant_id(&french));
    }

    #[test]
    fn terminal_fonts_use_only_approved_sources() {
        let graphics_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fonts_dir = graphics_root.join("fonts");
        let out = graphics_root.join("unused");
        let unscii = fonts_dir.join("unscii-16.woff");
        let terminal_inputs = |plan: Vec<super::generate::Source>,
                               expected: &[std::path::PathBuf]| {
            let terminal_fonts = plan
                .iter()
                .filter(|source| source.name.starts_with("xila_font_monospace_"))
                .collect::<Vec<_>>();
            assert_eq!(terminal_fonts.len(), 2);
            for source in terminal_fonts {
                assert_eq!(
                    source.inputs, expected,
                    "unexpected inputs for {}",
                    source.name
                );
            }
        };

        for locale in SHIPPED_LOCALES {
            let ranges = effective_ranges(locale, "en", &[]).unwrap();
            let plan = super::generate::sources(
                &graphics_root,
                &out,
                super::generate::DEFAULT_TEXT_SIZES,
                &ranges,
                "converter",
            )
            .unwrap();
            terminal_inputs(plan, std::slice::from_ref(&unscii));
        }

        for (locale, file) in [
            ("zh-CN", "SourceHanSansSC-Regular.otf"),
            ("zh", "SourceHanSansSC-Regular.otf"),
            ("ja", "SourceHanSansJP-Regular.otf"),
        ] {
            let ranges = effective_ranges(locale, "en", &[]).unwrap();
            assert_eq!(super::fonts::catalog_font(locale, "en"), Some(file));
            let catalog_font = std::path::Path::new(file);
            let symbols = super::catalogs::CatalogSymbols {
                cjk: "月午".into(),
                ..Default::default()
            };
            let plan = super::generate::sources_with_locale_catalogs(
                &graphics_root,
                &out,
                super::generate::DEFAULT_TEXT_SIZES,
                &ranges,
                "converter",
                Some(&symbols),
                catalog_font,
            )
            .unwrap();
            terminal_inputs(plan, &[unscii.clone(), fonts_dir.join(catalog_font)]);
        }
    }
}
