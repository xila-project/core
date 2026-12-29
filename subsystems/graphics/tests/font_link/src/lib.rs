// Only the tests call the crate. The library names it, so that Cargo does not report
// an unused dependency.
use graphics as _;

#[cfg(test)]
mod tests {
    #[test]
    fn generated_font_symbols_link() {
        let fonts = [
            graphics::fonts::get_font_small() as *const _,
            graphics::fonts::get_font_medium() as *const _,
            graphics::fonts::get_font_large() as *const _,
            graphics::fonts::get_font_extra_large() as *const _,
            graphics::fonts::get_font_monospace_small() as *const _,
            graphics::fonts::get_font_monospace_medium() as *const _,
        ];
        std::hint::black_box(fonts);
    }

    fn fonts() -> [&'static graphics::lvgl::lv_font_t; 6] {
        [
            graphics::fonts::get_font_small(),
            graphics::fonts::get_font_medium(),
            graphics::fonts::get_font_large(),
            graphics::fonts::get_font_extra_large(),
            graphics::fonts::get_font_monospace_small(),
            graphics::fonts::get_font_monospace_medium(),
        ]
    }

    fn enabled_alphabets() -> Vec<&'static graphics_font_pipeline_test::fonts::Alphabet> {
        graphics_font_pipeline_test::fonts::feature_alphabets(
            [
                ("glyphs_french", cfg!(feature = "glyphs_french")),
                ("glyphs_german", cfg!(feature = "glyphs_german")),
                ("glyphs_spanish", cfg!(feature = "glyphs_spanish")),
                ("glyphs_italian", cfg!(feature = "glyphs_italian")),
                ("glyphs_portuguese", cfg!(feature = "glyphs_portuguese")),
                ("glyphs_polish", cfg!(feature = "glyphs_polish")),
                ("glyphs_cyrillic", cfg!(feature = "glyphs_cyrillic")),
            ]
            .into_iter()
            .filter_map(|(feature, enabled)| enabled.then_some(feature)),
        )
        .unwrap()
    }

    fn has_glyph(font: &graphics::lvgl::lv_font_t, letter: char) -> bool {
        let mut descriptor = Default::default();
        unsafe {
            font.get_glyph_dsc.expect("font descriptor callback")(
                font,
                &mut descriptor,
                u32::from(letter),
                0,
            )
        }
    }

    #[test]
    fn selected_coverage_is_present_without_unrequested_accents() {
        let locale = option_env!("EMBEDDED_I18N_LOCALE").unwrap_or("en");
        let (_, fallback) = graphics_font_pipeline_test::config::read(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml"),
            None,
        );
        let alphabets = enabled_alphabets();
        let ranges =
            graphics_font_pipeline_test::fonts::effective_ranges(locale, &fallback, &alphabets)
                .unwrap();
        let accented = ranges.iter().any(|range| range.contains(&u32::from('é')));
        let [
            small,
            medium,
            large,
            extra_large,
            monospace_small,
            monospace_medium,
        ] = fonts();
        for font in [small, medium, large, extra_large] {
            // Shared punctuation, in every build.
            for letter in " ~A\u{a0}«°»\u{2013}\u{2014}‘’‚“”„•…€".chars() {
                assert!(
                    has_glyph(font, letter),
                    "missing {letter:?} at {}px",
                    font.line_height
                );
            }
        }
        for font in [monospace_small, monospace_medium] {
            // Unscii has no low-9 quotation marks; the other signs are present.
            for letter in " ~A\u{a0}«°»\u{2013}\u{2014}‘’“”•…€".chars() {
                assert!(
                    has_glyph(font, letter),
                    "missing {letter:?} at {}px",
                    font.line_height
                );
            }
        }
        for font in fonts() {
            assert_eq!(
                has_glyph(font, 'é'),
                accented,
                "accented coverage at {}px",
                font.line_height
            );
        }
        for font in [small, medium, large, extra_large] {
            let mut descriptor = Default::default();
            assert!(unsafe { font.get_glyph_dsc.unwrap()(font, &mut descriptor, 61441, 0) });
            // Montserrat has every letter of every alphabet.
            for alphabet in &alphabets {
                for letter in alphabet.characters.chars().chain(
                    alphabet
                        .ranges
                        .iter()
                        .cloned()
                        .flatten()
                        .filter_map(char::from_u32),
                ) {
                    assert!(
                        has_glyph(font, letter),
                        "missing {letter:?} of {} at {}px",
                        alphabet.feature,
                        font.line_height
                    );
                }
            }
        }
    }

    #[test]
    fn default_font_is_the_generated_medium_font() {
        // LVGL must not link its built-in Montserrat 14 (Core #1100).
        assert!(std::ptr::eq(
            unsafe { graphics::lvgl::lv_font_get_default() },
            graphics::fonts::get_font_medium(),
        ));
    }

    #[test]
    fn missing_glyphs_draw_a_visible_placeholder() {
        // No build selects the Georgian alphabet.
        for font in fonts() {
            let mut descriptor = graphics::lvgl::lv_font_glyph_dsc_t::default();
            let found =
                unsafe { graphics::lvgl::lv_font_get_glyph_dsc(font, &mut descriptor, 0x10d0, 0) };
            assert!(
                !found,
                "unexpected Georgian glyph at {}px",
                font.line_height
            );
            assert_eq!(descriptor.is_placeholder(), 1);
            assert!(descriptor.box_w > 0 && descriptor.box_h > 0 && descriptor.adv_w > 0);
        }
    }

    #[test]
    fn terminal_fonts_draw_the_marker_for_invalid_utf8() {
        let mut text = String::new();
        for chunk in b"a\xFF".utf8_chunks() {
            text.push_str(chunk.valid());
            if !chunk.invalid().is_empty() {
                text.push('?');
            }
        }
        for font in [
            graphics::fonts::get_font_monospace_small(),
            graphics::fonts::get_font_monospace_medium(),
        ] {
            for letter in text.chars() {
                assert!(
                    has_glyph(font, letter),
                    "missing {letter:?} at {}px",
                    font.line_height
                );
            }
        }
    }

    #[test]
    fn localized_fonts_contain_catalog_and_date_time_glyphs() {
        let locale = option_env!("EMBEDDED_I18N_LOCALE").unwrap_or("en");
        let (_, fallback) = graphics_font_pipeline_test::config::read(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml"),
            None,
        );
        let mut roots = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../.."
        ))];
        if let Some(extra) = std::env::var_os("XILA_FONT_CATALOG_ROOTS") {
            roots.extend(std::env::split_paths(&extra));
        }
        let roots: Vec<&std::path::Path> = roots.iter().map(std::path::PathBuf::as_path).collect();
        let mut symbols =
            graphics_font_pipeline_test::catalogs::collect_multiple(&roots, &[locale, &fallback])
                .unwrap();
        graphics_font_pipeline_test::catalogs::extend_with_date_time(
            &mut symbols,
            &[locale, &fallback],
        );
        if graphics_font_pipeline_test::fonts::uses_chinese(locale, &fallback) {
            assert!(symbols.cjk.contains('清') && symbols.cjk.contains('：'));
        }
        for font in [
            graphics::fonts::get_font_small(),
            graphics::fonts::get_font_medium(),
            graphics::fonts::get_font_large(),
            graphics::fonts::get_font_extra_large(),
            graphics::fonts::get_font_monospace_small(),
            graphics::fonts::get_font_monospace_medium(),
        ] {
            let lookup = font.get_glyph_dsc.expect("Font glyph lookup");
            for character in symbols
                .cjk
                .chars()
                .chain(symbols.other.chars())
                .chain("A0°•".chars())
            {
                let mut descriptor = Default::default();
                assert!(
                    unsafe { lookup(font, &mut descriptor, character as u32, 0) },
                    "Missing glyph for {character} at {}px",
                    font.line_height
                );
            }
        }
        if !graphics_font_pipeline_test::fonts::uses_catalog_subset(locale, &fallback) {
            return;
        }
        assert!(symbols.cjk.contains('月') && symbols.cjk.contains('午'));
        for font in [
            graphics::fonts::get_font_monospace_small(),
            graphics::fonts::get_font_monospace_medium(),
        ] {
            let lookup = font.get_glyph_dsc.expect("Font glyph lookup");
            let mut ascii = Default::default();
            assert!(unsafe { lookup(font, &mut ascii, u32::from('A'), 0) });
            for character in ['月', '午'] {
                let mut descriptor = Default::default();
                assert!(unsafe { lookup(font, &mut descriptor, character as u32, 0) });
                assert_eq!(
                    descriptor.adv_w,
                    ascii.adv_w * 2,
                    "expected a double-width advance for {character} at line height {}",
                    font.line_height,
                );
                assert!(descriptor.box_w > 0 && descriptor.box_h > 0);
            }
        }
    }

    #[test]
    fn terminal_fonts_exclude_unifont_glyphs() {
        // Code points that only existed in unscii-16-full via GNU Unifont (e.g.
        // Latin Extended-B glyphs drawn into French's 0xa0..0x250 range).
        const UNIFONT_ONLY_CODE_POINTS: &[u32] = &[0x01A4, 0x01B4, 0x01F1, 0x01F2, 0x01F3];
        for font in [
            graphics::fonts::get_font_monospace_small(),
            graphics::fonts::get_font_monospace_medium(),
        ] {
            let lookup = font.get_glyph_dsc.expect("Font glyph lookup");
            for &code_point in UNIFONT_ONLY_CODE_POINTS {
                let mut descriptor = Default::default();
                assert!(
                    !unsafe { lookup(font, &mut descriptor, code_point, 0) },
                    "Terminal font ({}px) unexpectedly contains Unifont-derived U+{code_point:04X}",
                    font.line_height
                );
            }
        }
    }
}
