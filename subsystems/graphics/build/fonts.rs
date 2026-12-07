//! Build-only glyph sets. Shared with the isolated font pipeline tests.
//!
//! The glyph set of a build is the union of:
//!
//! - printable ASCII and the shared punctuation, always;
//! - the alphabet of the selected locale and of each fallback locale;
//! - the alphabet of each enabled `glyphs_*` Cargo feature;
//! - the characters of the selected catalogs (added by `build.rs`).
//!
//! An alphabet is the letters of a language, not the whole Unicode block, so
//! a French build does not pay for Latin Extended-B. See decision record 0356.

use std::ops::Range;

use embedded_i18n::{get_locale_ranges, merge_contiguous_ranges};

/// Printable ASCII.
const BASIC_LATIN: Range<u32> = 0x20..0x7f;

/// Punctuation and signs that every build gets, whatever its alphabets:
/// no-break space, guillemets, degree sign, en dash, em dash, single and
/// double quotation marks, bullet, horizontal ellipsis and euro sign.
const PUNCTUATION: &str = "\u{a0}«°»\u{2013}\u{2014}‘’‚“”„•…€";

/// One glyph set that a board can select with a Cargo feature.
pub struct Alphabet {
    /// Cargo feature of `xila-graphics` that adds this alphabet.
    pub feature: &'static str,
    /// Base languages (normalized, without region) that use this alphabet.
    pub languages: &'static [&'static str],
    /// Letters and signs outside ASCII and the shared punctuation.
    pub characters: &'static str,
    /// Code point ranges added as whole ranges.
    pub ranges: &'static [Range<u32>],
}

/// Letters come from the main exemplar characters of each language (Unicode
/// CLDR), upper and lower case, plus the signs of its typography.
pub const ALPHABETS: &[Alphabet] = &[
    Alphabet {
        feature: "glyphs_french",
        languages: &["fr"],
        characters: "ÀÂÆÇÈÉÊËÎÏÔŒÙÛÜŸàâæçèéêëîïôœùûüÿ",
        ranges: &[],
    },
    Alphabet {
        feature: "glyphs_german",
        languages: &["de"],
        characters: "ÄÖÜßäöü",
        ranges: &[],
    },
    Alphabet {
        feature: "glyphs_spanish",
        languages: &["es"],
        characters: "ÁÉÍÑÓÚÜáéíñóúü¡¿ªº",
        ranges: &[],
    },
    Alphabet {
        feature: "glyphs_italian",
        languages: &["it"],
        characters: "ÀÈÉÌÍÎÒÓÙÚàèéìíîòóùú",
        ranges: &[],
    },
    Alphabet {
        feature: "glyphs_portuguese",
        languages: &["pt"],
        characters: "ÀÁÂÃÇÉÊÍÓÔÕÚàáâãçéêíóôõúªº",
        ranges: &[],
    },
    Alphabet {
        feature: "glyphs_polish",
        languages: &["pl"],
        characters: "ÓĄĆĘŁŃŚŹŻóąćęłńśźż",
        ranges: &[],
    },
    Alphabet {
        // Russian, Ukrainian, Belarusian, Bulgarian, Serbian and Macedonian.
        feature: "glyphs_cyrillic",
        languages: &["ru", "uk", "be", "bg", "sr", "mk"],
        characters: "ʼ№",
        ranges: &[0x400..0x460, 0x490..0x492],
    },
];

pub fn catalog_font(locale: &str, fallback: &str) -> Option<&'static str> {
    std::iter::once(locale)
        .chain(fallback.split(','))
        .find_map(|locale| match normalize_locale(locale).as_str() {
            "ja" | "ja-JP" => Some("SourceHanSansJP-Regular.otf"),
            "zh" | "zh-CN" => Some("SourceHanSansSC-Regular.otf"),
            _ => None,
        })
}

#[allow(dead_code)]
pub fn uses_catalog_subset(locale: &str, fallback: &str) -> bool {
    catalog_font(locale, fallback).is_some()
}

#[allow(dead_code)]
pub fn uses_chinese(locale: &str, fallback: &str) -> bool {
    std::iter::once(locale)
        .chain(fallback.split(','))
        .any(|locale| matches!(normalize_locale(locale).as_str(), "zh" | "zh-CN"))
}

pub fn normalize_locale(locale: &str) -> String {
    locale
        .trim()
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .enumerate()
        .map(|(index, part)| {
            if index > 0 && part.len() == 2 {
                part.to_ascii_uppercase()
            } else {
                part.to_ascii_lowercase()
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// Convert characters to one range for each code point.
pub fn character_ranges(characters: &str) -> impl Iterator<Item = Range<u32>> + '_ {
    characters.chars().map(|character| {
        let code_point = u32::from(character);
        code_point..code_point + 1
    })
}

fn alphabet_ranges(alphabet: &Alphabet) -> impl Iterator<Item = Range<u32>> + '_ {
    character_ranges(alphabet.characters).chain(alphabet.ranges.iter().cloned())
}

/// The alphabet of a locale, or the Unicode blocks of `embedded-i18n` for a
/// locale without an alphabet (Chinese, Japanese and other languages).
fn locale_ranges(locale: &str) -> Result<Vec<Range<u32>>, String> {
    let normalized = normalize_locale(locale);
    let language = normalized.split('-').next().unwrap_or_default();
    if language == "en" {
        return Ok(Vec::new());
    }
    if let Some(alphabet) = ALPHABETS
        .iter()
        .find(|alphabet| alphabet.languages.contains(&language))
    {
        return Ok(alphabet_ranges(alphabet).collect());
    }
    let mut candidate = normalized;
    loop {
        if let Some(ranges) = get_locale_ranges(&candidate) {
            return Ok(ranges.to_vec());
        }
        match candidate.rfind('-') {
            Some(index) => candidate.truncate(index),
            None => return Err(format!("Unsupported font locale: {locale}")),
        }
    }
}

/// Look up the alphabet of each enabled Cargo feature.
pub fn feature_alphabets<'a>(
    features: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<&'static Alphabet>, String> {
    features
        .into_iter()
        .map(|feature| {
            ALPHABETS
                .iter()
                .find(|alphabet| alphabet.feature == feature)
                .ok_or_else(|| format!("Unknown glyph set feature: {feature}"))
        })
        .collect()
}

/// Glyph ranges for the locale, its fallbacks and the enabled alphabets,
/// without the catalog characters.
pub fn effective_ranges(
    locale: &str,
    fallback: &str,
    alphabets: &[&Alphabet],
) -> Result<Vec<Range<u32>>, String> {
    let mut ranges = vec![BASIC_LATIN];
    ranges.extend(character_ranges(PUNCTUATION));
    ranges.extend(locale_ranges(locale)?);
    for fallback in fallback.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        ranges.extend(locale_ranges(fallback)?);
    }
    for alphabet in alphabets {
        ranges.extend(alphabet_ranges(alphabet));
    }
    Ok(merge_contiguous_ranges(ranges))
}

/// Add characters, such as the catalog characters, to merged ranges.
pub fn with_characters(ranges: &[Range<u32>], characters: &str) -> Vec<Range<u32>> {
    merge_contiguous_ranges(
        ranges
            .iter()
            .cloned()
            .chain(character_ranges(characters))
            .collect(),
    )
}
