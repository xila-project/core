//! Build-only source of the on-screen keyboard: the default layout and the
//! accent pages. Shared with the isolated font pipeline tests.
//!
//! The accent pages hold only characters of the glyph set of the build, so a
//! key cannot show a character without a glyph. See decision record 0394.

use std::{fmt::Write, ops::Range};

use crate::fonts::normalize_locale;

/// Lowercase letters and signs of the accent pages, in the order of the keys.
/// It holds each letter of the Latin alphabets of `fonts::ALPHABETS`.
pub const ACCENTS: &str = "àâäáãąæçćèéêëęîïìíłñńôöòóõœśßùûüúÿźż¿¡ªº";
/// Signs that each build has. They complete a page and never cause one.
const SIGNS: &str = "€°«»";
/// More keys in a row are too narrow for a finger on a 320 pixel screen.
const MAXIMUM_COLUMNS: usize = 11;

fn contains(ranges: &[Range<u32>], character: char) -> bool {
    ranges
        .iter()
        .any(|range| range.contains(&u32::from(character)))
}

/// The uppercase letter, when it is one character that has a glyph.
fn uppercase(ranges: &[Range<u32>], character: char) -> char {
    let mut upper = character.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(upper), None) if contains(ranges, upper) => upper,
        _ => character,
    }
}

/// The lowercase and uppercase keys that a glyph set permits, or `None` when
/// the glyph set has no accented letter.
pub fn accents(ranges: &[Range<u32>]) -> Option<[Vec<char>; 2]> {
    let mut lower: Vec<char> = ACCENTS
        .chars()
        .filter(|character| contains(ranges, *character))
        .collect();
    if lower.len() < 2 {
        return None;
    }
    lower.extend(SIGNS.chars().filter(|sign| contains(ranges, *sign)));
    let upper = lower
        .iter()
        .map(|character| uppercase(ranges, *character))
        .collect();
    Some([lower, upper])
}

/// The layout of a locale, if its Cargo feature is on.
pub fn default_layout(locale: &str, azerty: bool, qwertz: bool) -> &'static str {
    let locale = normalize_locale(locale);
    match locale.split('-').next() {
        Some("fr") if azerty => "Azerty",
        Some("de") if qwertz => "Qwertz",
        _ => "Qwerty",
    }
}

/// Rust source that `src/on_screen_keyboard/layout.rs` includes.
pub fn source(default_layout: &str, accents: Option<&[Vec<char>; 2]>) -> String {
    let mut source = format!("const DEFAULT: KeyboardLayout = KeyboardLayout::{default_layout};\n");
    let Some([lower, upper]) = accents else {
        source.push_str("pub(super) const ROWS: i32 = 4;\n");
        return source;
    };
    let mut write = |text: std::fmt::Arguments| source.write_fmt(text).expect("write to a string");
    write(format_args!(
        "const ACCENTS_KEY: &CStr = c\"{}{}\";\n",
        lower[0], lower[1]
    ));
    write(format_args!(
        "const ACCENT_COUNT: usize = {};\n",
        lower.len()
    ));
    let rows = lower.len().div_ceil(MAXIMUM_COLUMNS);
    let columns = lower.len().div_ceil(rows);
    // The letter pages have four rows. An accent page adds the bottom row.
    write(format_args!(
        "pub(super) const ROWS: i32 = {};\n",
        (rows + 1).max(4)
    ));
    for (name, back, characters) in [
        ("ACCENTS_LOWER", "LOWER_KEY", lower),
        ("ACCENTS_UPPER", "UPPER_KEY", upper),
    ] {
        write(format_args!(
            "static {name}: Page = page!(ACCENT_CONTROLS, [{back}];\n"
        ));
        for row in characters.chunks(columns) {
            let keys: Vec<String> = row
                .iter()
                .map(|character| format!("c\"{character}\""))
                .collect();
            write(format_args!("    [{}]\n", keys.join(", ")));
        }
        write(format_args!(");\n"));
    }
    source
}
