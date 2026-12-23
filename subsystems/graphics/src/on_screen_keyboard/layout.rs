//! Pages of the on-screen keyboard: a lowercase and an uppercase page for each
//! layout, and the accent pages that `build/keyboard.rs` generates from the
//! glyph set. The page of digits and signs stays the one of LVGL.
//!
//! LVGL keeps its keyboard maps in one table for all keyboards. These pages go
//! directly to the button matrix of the system keyboard, so that a keyboard of
//! an application keeps the LVGL maps and never shows the accent key, which
//! only the system keyboard handles. See decision record 0394.

use core::ffi::{CStr, c_char};

use crate::{
    lvgl::{self, lv_buttonmatrix_ctrl_t},
    symbol::{self, BACKSPACE, NEW_LINE as ENTER},
};

/// The arrangement of the letters on the on-screen keyboard.
///
/// A build has only the layouts of its Cargo features.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyboardLayout {
    Qwerty,
    #[cfg(feature = "keyboard_azerty")]
    Azerty,
    #[cfg(feature = "keyboard_qwertz")]
    Qwertz,
}

impl KeyboardLayout {
    /// The layouts of this build.
    pub const AVAILABLE: &[Self] = &[
        Self::Qwerty,
        #[cfg(feature = "keyboard_azerty")]
        Self::Azerty,
        #[cfg(feature = "keyboard_qwertz")]
        Self::Qwertz,
    ];

    /// The layout of the language of this build, or QWERTY when the build does
    /// not have that layout.
    pub const DEFAULT: Self = DEFAULT;

    /// The name to show in a list. It is the same in each language.
    pub const fn name(self) -> &'static CStr {
        match self {
            Self::Qwerty => c"QWERTY",
            #[cfg(feature = "keyboard_azerty")]
            Self::Azerty => c"AZERTY",
            #[cfg(feature = "keyboard_qwertz")]
            Self::Qwertz => c"QWERTZ",
        }
    }

    /// The number of the layout in stored preferences, from 1 to 3. It does not
    /// depend on the Cargo features.
    pub(crate) const fn identifier(self) -> u8 {
        match self {
            Self::Qwerty => 1,
            #[cfg(feature = "keyboard_azerty")]
            Self::Azerty => 2,
            #[cfg(feature = "keyboard_qwertz")]
            Self::Qwertz => 3,
        }
    }

    /// The layout with this number, if this build has it.
    pub(crate) fn from_identifier(identifier: u8) -> Option<Self> {
        Self::AVAILABLE
            .iter()
            .copied()
            .find(|layout| layout.identifier() == identifier)
    }

    pub(super) const fn page(self, is_upper: bool) -> &'static Page {
        match (self, is_upper) {
            (Self::Qwerty, false) => &QWERTY_LOWER,
            (Self::Qwerty, true) => &QWERTY_UPPER,
            #[cfg(feature = "keyboard_azerty")]
            (Self::Azerty, false) => &AZERTY_LOWER,
            #[cfg(feature = "keyboard_azerty")]
            (Self::Azerty, true) => &AZERTY_UPPER,
            #[cfg(feature = "keyboard_qwertz")]
            (Self::Qwertz, false) => &QWERTZ_LOWER,
            #[cfg(feature = "keyboard_qwertz")]
            (Self::Qwertz, true) => &QWERTZ_UPPER,
        }
    }
}

/// One page, in the format of the LVGL button matrix.
pub(super) struct Page {
    /// The text of each key. A line feed ends a row and an empty text the page.
    pub(super) map: &'static [*const c_char],
    /// The width and the behavior of each key, without the row ends.
    pub(super) controls: &'static [lv_buttonmatrix_ctrl_t],
}

// SAFETY: a page is constant data and its pointers refer to string literals.
unsafe impl Sync for Page {}

// `lv_keyboard_def_event_cb` compares the text of a key with these texts.
const SPECIAL_KEY: &CStr = c"1#";
const LOWER_KEY: &CStr = c"abc";
const UPPER_KEY: &CStr = c"ABC";

macro_rules! page {
    ($controls:expr, [$($switch:expr)?]; $([$($key:expr),+ $(,)?])+) => {{
        // LVGL reads one control for each key of the map. The bottom row has
        // five keys, and the key that changes the page.
        assert!($controls.len() == [$($($key,)+)+ $($switch,)?].len() + 5);
        Page {
            map: &[
                $($($key.as_ptr(),)+ c"\n".as_ptr(),)+
                symbol::KEYBOARD.as_ptr(),
                $($switch.as_ptr(),)?
                symbol::LEFT.as_ptr(),
                c" ".as_ptr(),
                symbol::RIGHT.as_ptr(),
                symbol::OK.as_ptr(),
                c"".as_ptr(),
            ],
            controls: &$controls,
        }
    }};
}

#[cfg(keyboard_accents)]
macro_rules! letters {
    ($controls:expr; $($rows:tt)+) => { page!($controls, [ACCENTS_KEY]; $($rows)+) };
}
#[cfg(not(keyboard_accents))]
macro_rules! letters {
    ($controls:expr; $($rows:tt)+) => { page!($controls, []; $($rows)+) };
}

include!(concat!(env!("OUT_DIR"), "/keyboard.rs"));

/// A key that types a character while the finger is on it, and repeats.
const TYPED: lv_buttonmatrix_ctrl_t = 0;
/// The color of a key that is not a letter.
const COLORED: lv_buttonmatrix_ctrl_t = lvgl::lv_buttonmatrix_ctrl_t_LV_BUTTONMATRIX_CTRL_CHECKED;
/// A key that replaces the page acts once and only when the finger leaves it.
/// Otherwise the finger would continue on a key of the new page.
const ONCE: lv_buttonmatrix_ctrl_t = lvgl::lv_buttonmatrix_ctrl_t_LV_BUTTONMATRIX_CTRL_CLICK_TRIG
    | lvgl::lv_buttonmatrix_ctrl_t_LV_BUTTONMATRIX_CTRL_NO_REPEAT;

/// The bottom row: hide, change the page, left, space, right and accept.
const BOTTOM_ROW: &[(usize, lv_buttonmatrix_ctrl_t)] = &[
    #[cfg(keyboard_accents)]
    (1, COLORED | ONCE | 2),
    (1, COLORED | ONCE | 2),
    (1, COLORED | 2),
    (1, TYPED | 6),
    (1, COLORED | 2),
    (1, COLORED | ONCE | 2),
];

/// Expand groups of equal keys, then the bottom row.
const fn controls<const COUNT: usize>(
    groups: &[(usize, lv_buttonmatrix_ctrl_t)],
) -> [lv_buttonmatrix_ctrl_t; COUNT] {
    let mut controls = [0; COUNT];
    let mut index = 0;
    let mut group = 0;
    while group < groups.len() + BOTTOM_ROW.len() {
        let (count, control) = if group < groups.len() {
            groups[group]
        } else {
            BOTTOM_ROW[group - groups.len()]
        };
        let end = index + count;
        while index < end {
            controls[index] = control;
            index += 1;
        }
        group += 1;
    }
    assert!(index == COUNT);
    controls
}

/// The keys of a layout, with the widths of the LVGL keyboard. `third` counts
/// the letters between the two signs and the three signs of the third row.
const fn letter_controls<const COUNT: usize>(
    first: usize,
    second: usize,
    third: usize,
) -> [lv_buttonmatrix_ctrl_t; COUNT] {
    controls(&[
        (1, COLORED | ONCE | 5),
        (first, TYPED | 4),
        (1, COLORED | 7),
        (1, COLORED | ONCE | 6),
        (second, TYPED | 3),
        (1, COLORED | 7),
        (2, COLORED | 1),
        (third, TYPED | 1),
        (3, COLORED | 1),
    ])
}

/// Mode keys, backspace, enter and signs, without the letters.
const OTHER_KEYS: usize = 9 + BOTTOM_ROW.len();

static QWERTY_CONTROLS: [lv_buttonmatrix_ctrl_t; 26 + OTHER_KEYS] = letter_controls(10, 9, 7);
static QWERTY_LOWER: Page = letters!(QWERTY_CONTROLS;
    [SPECIAL_KEY, c"q", c"w", c"e", c"r", c"t", c"y", c"u", c"i", c"o", c"p", BACKSPACE]
    [UPPER_KEY, c"a", c"s", c"d", c"f", c"g", c"h", c"j", c"k", c"l", ENTER]
    [c"_", c"-", c"z", c"x", c"c", c"v", c"b", c"n", c"m", c".", c",", c":"]
);
static QWERTY_UPPER: Page = letters!(QWERTY_CONTROLS;
    [SPECIAL_KEY, c"Q", c"W", c"E", c"R", c"T", c"Y", c"U", c"I", c"O", c"P", BACKSPACE]
    [LOWER_KEY, c"A", c"S", c"D", c"F", c"G", c"H", c"J", c"K", c"L", ENTER]
    [c"_", c"-", c"Z", c"X", c"C", c"V", c"B", c"N", c"M", c".", c",", c":"]
);

// The apostrophe takes the place that the letter M leaves in the third row.
#[cfg(feature = "keyboard_azerty")]
static AZERTY_CONTROLS: [lv_buttonmatrix_ctrl_t; 27 + OTHER_KEYS] = letter_controls(10, 10, 7);
#[cfg(feature = "keyboard_azerty")]
static AZERTY_LOWER: Page = letters!(AZERTY_CONTROLS;
    [SPECIAL_KEY, c"a", c"z", c"e", c"r", c"t", c"y", c"u", c"i", c"o", c"p", BACKSPACE]
    [UPPER_KEY, c"q", c"s", c"d", c"f", c"g", c"h", c"j", c"k", c"l", c"m", ENTER]
    [c"_", c"-", c"w", c"x", c"c", c"v", c"b", c"n", c"'", c".", c",", c":"]
);
#[cfg(feature = "keyboard_azerty")]
static AZERTY_UPPER: Page = letters!(AZERTY_CONTROLS;
    [SPECIAL_KEY, c"A", c"Z", c"E", c"R", c"T", c"Y", c"U", c"I", c"O", c"P", BACKSPACE]
    [LOWER_KEY, c"Q", c"S", c"D", c"F", c"G", c"H", c"J", c"K", c"L", c"M", ENTER]
    [c"_", c"-", c"W", c"X", c"C", c"V", c"B", c"N", c"'", c".", c",", c":"]
);

#[cfg(feature = "keyboard_qwertz")]
static QWERTZ_CONTROLS: [lv_buttonmatrix_ctrl_t; 30 + OTHER_KEYS] = letter_controls(11, 11, 8);
#[cfg(feature = "keyboard_qwertz")]
static QWERTZ_LOWER: Page = letters!(QWERTZ_CONTROLS;
    [SPECIAL_KEY, c"q", c"w", c"e", c"r", c"t", c"z", c"u", c"i", c"o", c"p", c"ü", BACKSPACE]
    [UPPER_KEY, c"a", c"s", c"d", c"f", c"g", c"h", c"j", c"k", c"l", c"ö", c"ä", ENTER]
    [c"_", c"-", c"y", c"x", c"c", c"v", c"b", c"n", c"m", c"ß", c".", c",", c":"]
);
#[cfg(feature = "keyboard_qwertz")]
static QWERTZ_UPPER: Page = letters!(QWERTZ_CONTROLS;
    [SPECIAL_KEY, c"Q", c"W", c"E", c"R", c"T", c"Z", c"U", c"I", c"O", c"P", c"Ü", BACKSPACE]
    [LOWER_KEY, c"A", c"S", c"D", c"F", c"G", c"H", c"J", c"K", c"L", c"Ö", c"Ä", ENTER]
    [c"_", c"-", c"Y", c"X", c"C", c"V", c"B", c"N", c"M", c"ß", c".", c",", c":"]
);

#[cfg(keyboard_accents)]
static ACCENT_CONTROLS: [lv_buttonmatrix_ctrl_t; ACCENT_COUNT + BOTTOM_ROW.len()] =
    controls(&[(ACCENT_COUNT, TYPED | ONCE | 1)]);

#[cfg(keyboard_accents)]
impl Page {
    pub(super) const fn accents(is_upper: bool) -> &'static Self {
        if is_upper {
            &ACCENTS_UPPER
        } else {
            &ACCENTS_LOWER
        }
    }

    /// Whether the key with this text opens the accent page.
    pub(super) fn opens_accents(text: &CStr) -> bool {
        text == ACCENTS_KEY
    }

    /// Whether the key with this index is an accented character. These keys
    /// come first on an accent page.
    pub(super) const fn is_accent(index: u32) -> bool {
        (index as usize) < ACCENT_COUNT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texts of the keys, without the line ends and the end mark.
    fn keys(page: &Page) -> impl Iterator<Item = &'static CStr> {
        page.map
            .iter()
            .map(|&text| unsafe { CStr::from_ptr(text) })
            .filter(|&text| text != c"\n" && text != c"")
    }

    /// The compiler makes the tables, so this test makes them again and
    /// compares the role and the width of each key with its text.
    #[test]
    fn each_key_has_the_control_of_its_text() {
        let first = core::hint::black_box(10);
        assert_eq!(letter_controls(first, 9, 7), QWERTY_CONTROLS);
        #[cfg(feature = "keyboard_azerty")]
        assert_eq!(letter_controls(first, 10, 7), AZERTY_CONTROLS);
        #[cfg(feature = "keyboard_qwertz")]
        assert_eq!(letter_controls(first + 1, 11, 8), QWERTZ_CONTROLS);

        for &layout in KeyboardLayout::AVAILABLE {
            for is_upper in [false, true] {
                let page = layout.page(is_upper);
                assert_eq!(keys(page).count(), page.controls.len());
                for (key, &control) in keys(page).zip(page.controls) {
                    let mut characters = key.to_str().unwrap().chars();
                    let is_letter = characters.next().is_some_and(char::is_alphabetic)
                        && characters.next().is_none();
                    let is_mode = [SPECIAL_KEY, UPPER_KEY, LOWER_KEY].contains(&key);
                    if is_mode {
                        assert_eq!(control & (COLORED | ONCE), COLORED | ONCE, "{key:?}");
                    } else if [BACKSPACE, ENTER].contains(&key) {
                        assert_eq!(control, COLORED | 7, "{key:?}");
                    } else if is_letter {
                        assert_eq!(control & (COLORED | ONCE), TYPED, "{key:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn each_layout_has_its_own_name() {
        for (index, layout) in KeyboardLayout::AVAILABLE.iter().enumerate() {
            assert!(!layout.name().is_empty());
            assert!(
                KeyboardLayout::AVAILABLE[..index]
                    .iter()
                    .all(|other| other.name() != layout.name())
            );
        }
    }
}
