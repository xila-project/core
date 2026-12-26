//! High contrast light and dark palettes for the theme. They do not claim
//! conformity to any accessibility standard.
//!
//! Two roles of `lv_theme_shadcn_styles.c` limit the ratios:
//!
//! - `input` is the border of the inputs, and also the surface under the text of
//!   the control keys of the on-screen keyboard and the track of a switch that
//!   is off. A 7:1 text ratio and a 7:1 border ratio cannot both hold, because
//!   their product is at most 21.
//! - A destructive button writes `destructive` on a mix of `destructive` and
//!   `background`. No color reaches 7:1 on a 40 % mix of itself over black, the
//!   fill of a pressed button in the dark mode.
//!
//! The test lists each pair that it covers, and each pair that it leaves out
//! with its ratio.

use crate::{color::Color, lvgl};

const fn rgb(red: u8, green: u8, blue: u8) -> lvgl::lv_color_t {
    Color::new(red, green, blue).into_lvgl_color()
}

static LIGHT: lvgl::lv_theme_shadcn_palette_t = lvgl::lv_theme_shadcn_palette_t {
    background: rgb(0xff, 0xff, 0xff),
    foreground: rgb(0x00, 0x00, 0x00),
    card: rgb(0xff, 0xff, 0xff),
    card_fg: rgb(0x00, 0x00, 0x00),
    popover: rgb(0xff, 0xff, 0xff),
    popover_fg: rgb(0x00, 0x00, 0x00),
    primary: rgb(0x00, 0x2d, 0x72),
    primary_fg: rgb(0xff, 0xff, 0xff),
    secondary: rgb(0xe4, 0xe4, 0xe7),
    secondary_fg: rgb(0x00, 0x00, 0x00),
    muted: rgb(0xf0, 0xf0, 0xf3),
    muted_fg: rgb(0x2e, 0x2e, 0x33),
    accent: rgb(0xe4, 0xe4, 0xe7),
    accent_fg: rgb(0x00, 0x00, 0x00),
    destructive: rgb(0x5a, 0x00, 0x00),
    destructive_fg: rgb(0xff, 0xff, 0xff),
    border: rgb(0x4a, 0x4a, 0x52),
    input: rgb(0x92, 0x92, 0x92),
    ring: rgb(0x00, 0x2d, 0x72),
    chart: [
        rgb(0x00, 0x2d, 0x72),
        rgb(0x5a, 0x00, 0x00),
        rgb(0x00, 0x5a, 0x32),
        rgb(0x4c, 0x1d, 0x95),
        rgb(0x18, 0x18, 0x1b),
    ],
    dark: false,
};

static DARK: lvgl::lv_theme_shadcn_palette_t = lvgl::lv_theme_shadcn_palette_t {
    background: rgb(0x00, 0x00, 0x00),
    foreground: rgb(0xff, 0xff, 0xff),
    card: rgb(0x0a, 0x0a, 0x0a),
    card_fg: rgb(0xff, 0xff, 0xff),
    popover: rgb(0x0a, 0x0a, 0x0a),
    popover_fg: rgb(0xff, 0xff, 0xff),
    primary: rgb(0x93, 0xc5, 0xfd),
    primary_fg: rgb(0x00, 0x00, 0x00),
    secondary: rgb(0x27, 0x27, 0x2a),
    secondary_fg: rgb(0xff, 0xff, 0xff),
    muted: rgb(0x1c, 0x1c, 0x1f),
    muted_fg: rgb(0xe4, 0xe4, 0xe7),
    accent: rgb(0x27, 0x27, 0x2a),
    accent_fg: rgb(0xff, 0xff, 0xff),
    destructive: rgb(0xff, 0x99, 0x99),
    destructive_fg: rgb(0x00, 0x00, 0x00),
    border: rgb(0xa1, 0xa1, 0xaa),
    input: rgb(0x5e, 0x5e, 0x5e),
    ring: rgb(0x93, 0xc5, 0xfd),
    chart: [
        rgb(0x93, 0xc5, 0xfd),
        rgb(0xff, 0x99, 0x99),
        rgb(0x86, 0xef, 0xac),
        rgb(0xfd, 0xe0, 0x47),
        rgb(0xe4, 0xe4, 0xe7),
    ],
    dark: true,
};

pub(crate) const fn palette(is_dark: bool) -> &'static lvgl::lv_theme_shadcn_palette_t {
    if is_dark { &DARK } else { &LIGHT }
}

pub(super) unsafe fn update_display(display: *mut lvgl::lv_display_t, is_dark: bool) {
    unsafe { lvgl::lv_theme_shadcn_set_palette(display, palette(is_dark)) };
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    extern crate std;

    use super::{palette, update_display};
    use crate::{lvgl, theme::initialize_display};

    const MINIMUM_TEXT_CONTRAST: f64 = 7.0;
    /// `input` is a surface under text and also a border.
    const MINIMUM_CONTROL_KEY_CONTRAST: f64 = 4.5;
    const MINIMUM_INPUT_CONTRAST: f64 = 3.0;
    const MINIMUM_DARK_HOVERED_DESTRUCTIVE_CONTRAST: f64 = 5.9;
    const MINIMUM_DARK_PRESSED_DESTRUCTIVE_CONTRAST: f64 = 4.4;

    // The opacities and mixes of `lv_theme_shadcn_styles.c`.
    const OPACITY_10: u8 = 25;
    const OPACITY_20: u8 = 51;
    const OPACITY_30: u8 = 76;
    const OPACITY_40: u8 = 102;
    const OPACITY_80: u8 = 204;
    const OPACITY_90: u8 = 229;
    const PRESS_MIX: u8 = 26;
    const PRESS_ACCENT_MIX: u8 = 38;

    fn linearize(channel: u8) -> f64 {
        let value = f64::from(channel) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }

    fn relative_luminance(color: lvgl::lv_color_t) -> f64 {
        0.2126 * linearize(color.red)
            + 0.7152 * linearize(color.green)
            + 0.0722 * linearize(color.blue)
    }

    fn contrast_ratio(first: lvgl::lv_color_t, second: lvgl::lv_color_t) -> f64 {
        let first = relative_luminance(first);
        let second = relative_luminance(second);
        (first.max(second) + 0.05) / (first.min(second) + 0.05)
    }

    /// The color that a 16-bit display shows.
    fn quantize_rgb565(color: lvgl::lv_color_t) -> lvgl::lv_color_t {
        lvgl::lv_color_t {
            red: (color.red & 0xf8) | (color.red >> 5),
            green: (color.green & 0xfc) | (color.green >> 6),
            blue: (color.blue & 0xf8) | (color.blue >> 5),
        }
    }

    fn assert_palette_contrast(name: &str, p: &lvgl::lv_theme_shadcn_palette_t) {
        let mix = |first, second, opacity| unsafe { lvgl::lv_color_mix(first, second, opacity) };
        let dark_or = |dark, light| if p.dark { dark } else { light };

        let field = if p.dark {
            mix(p.input, p.background, OPACITY_30)
        } else {
            p.background
        };
        let destructive_fill = |opacity| mix(p.destructive, p.background, opacity);
        let primary_hovered = mix(p.primary, p.background, OPACITY_90);
        let primary_pressed = mix(p.primary_fg, p.primary, PRESS_MIX);
        let secondary_hovered = mix(p.secondary, p.background, OPACITY_80);
        // Also the pressed key of the keyboard, control keys included.
        let secondary_pressed = mix(p.secondary_fg, p.secondary, PRESS_MIX);
        let accent_pressed = mix(p.foreground, p.accent, PRESS_ACCENT_MIX);
        let switch_knob = if p.dark { p.foreground } else { p.background };
        let switch_track_hovered = mix(p.input, p.foreground, OPACITY_90);

        // Text, borders and indicators that need 7:1. A pair is
        // (name, color, surface, minimum).
        const TEXT: f64 = MINIMUM_TEXT_CONTRAST;
        #[rustfmt::skip]
        let pairs = [
            ("foreground on background", p.foreground, p.background, TEXT),
            ("foreground on card", p.foreground, p.card, TEXT),
            ("foreground on muted", p.foreground, p.muted, TEXT),
            ("foreground on secondary", p.foreground, p.secondary, TEXT),
            ("foreground on input field", p.foreground, field, TEXT),
            ("card_fg on card", p.card_fg, p.card, TEXT),
            ("popover_fg on popover", p.popover_fg, p.popover, TEXT),
            ("muted_fg on background", p.muted_fg, p.background, TEXT),
            ("muted_fg on card", p.muted_fg, p.card, TEXT),
            ("muted_fg on popover", p.muted_fg, p.popover, TEXT),
            ("muted_fg on muted", p.muted_fg, p.muted, TEXT),
            ("muted_fg on input field", p.muted_fg, field, TEXT),
            ("primary_fg on primary", p.primary_fg, p.primary, TEXT),
            ("primary_fg on hovered primary", p.primary_fg, primary_hovered, TEXT),
            ("primary_fg on pressed primary", p.primary_fg, primary_pressed, TEXT),
            ("secondary_fg on secondary", p.secondary_fg, p.secondary, TEXT),
            ("secondary_fg on hovered secondary", p.secondary_fg, secondary_hovered, TEXT),
            ("secondary_fg on pressed secondary", p.secondary_fg, secondary_pressed, TEXT),
            ("accent_fg on accent", p.accent_fg, p.accent, TEXT),
            ("accent_fg on pressed accent", p.accent_fg, accent_pressed, TEXT),
            ("destructive_fg on destructive", p.destructive_fg, p.destructive, TEXT),
            ("destructive on background", p.destructive, p.background, TEXT),
            ("destructive on card", p.destructive, p.card, TEXT),
            ("destructive button", p.destructive,
                destructive_fill(dark_or(OPACITY_20, OPACITY_10)), TEXT),
            ("hovered destructive button", p.destructive,
                destructive_fill(dark_or(OPACITY_30, OPACITY_20)),
                if p.dark { MINIMUM_DARK_HOVERED_DESTRUCTIVE_CONTRAST } else { TEXT }),
            ("pressed destructive button", p.destructive,
                destructive_fill(dark_or(OPACITY_40, OPACITY_30)),
                if p.dark { MINIMUM_DARK_PRESSED_DESTRUCTIVE_CONTRAST } else { TEXT }),
            ("control key text", p.foreground, p.input, MINIMUM_CONTROL_KEY_CONTRAST),
            ("switch knob on track", switch_knob, p.input, MINIMUM_INPUT_CONTRAST),
            ("switch knob on hovered track", switch_knob, switch_track_hovered,
                MINIMUM_INPUT_CONTRAST),
            ("input border on background", p.input, p.background, MINIMUM_INPUT_CONTRAST),
            ("input border on card", p.input, p.card, MINIMUM_INPUT_CONTRAST),
            ("control key on keyboard", p.input, p.popover, MINIMUM_INPUT_CONTRAST),
            ("border on background", p.border, p.background, TEXT),
            ("border on card", p.border, p.card, TEXT),
            ("border on popover", p.border, p.popover, TEXT),
            ("ring on background", p.ring, p.background, TEXT),
            ("ring on card", p.ring, p.card, TEXT),
            ("primary on background", p.primary, p.background, TEXT),
            ("primary on card", p.primary, p.card, TEXT),
            ("primary on muted", p.primary, p.muted, TEXT),
            ("primary on secondary", p.primary, p.secondary, TEXT),
        ];
        let charts = p.chart.iter().flat_map(|&color| {
            [
                ("chart color on background", color, p.background, TEXT),
                ("chart color on card", color, p.card, TEXT),
            ]
        });

        // The pairs that stay out, with light / dark ratios in RGB888, then in
        // RGB565.
        //
        // Disabled controls. LVGL draws the fill and then the text at 50 %
        // opacity, without a layer. The surface is `background` or `card`.
        // - text: 3.95 / 5.24-5.29, 3.81 / 5.06-5.46
        // - primary button: 1.82 / 2.10-2.20, 1.80 / 2.13-2.23
        // - secondary button: 3.91 / 5.21-5.24, 3.93 / 5.18-5.55
        // - destructive button: 3.33 / 3.09-3.12, 3.30 / 3.12-3.16
        // Other states:
        // - hovered checkbox, `input` border on `accent`: 2.45 / 2.30,
        //   2.50 / 2.33
        // - close button icon at rest, 70 % opacity: 8.45 / 9.66-9.90,
        //   8.57 / 9.85-10.00
        // - scrollbar at 40 % opacity: 2.29 / 3.10-3.20, 2.30 / 3.01-3.26
        // Dark destructive badge, 60 % `destructive` under `destructive_fg`:
        // 4.00-4.24, 3.99-4.13. The light badge is `destructive_fg` on
        // `destructive`.
        // Fills that carry no text:
        // - `secondary` or `accent` (keys, bar and arc tracks, selected option):
        //   1.27 / 1.33-1.41, 1.24 / 1.29-1.35
        // - `muted` (slider track, skeleton, checked tab): 1.14 / 1.16-1.24,
        //   1.10 / 1.16-1.22

        for (label, color, surface, minimum) in pairs.into_iter().chain(charts) {
            // LVGL mixes in RGB888. The display then truncates the result.
            for (format, color, surface) in [
                ("RGB888", color, surface),
                ("RGB565", quantize_rgb565(color), quantize_rgb565(surface)),
            ] {
                let ratio = contrast_ratio(color, surface);
                assert!(
                    ratio >= minimum,
                    "{name} {format} {label}: {ratio:.2}:1 is below {minimum:.1}:1"
                );
            }
        }
    }

    #[test]
    fn high_contrast_palettes_meet_contrast_minimum() {
        for (name, is_dark) in [("light", false), ("dark", true)] {
            assert_eq!(palette(is_dark).dark, is_dark);
            assert_palette_contrast(name, palette(is_dark));
        }
    }

    #[test]
    fn high_contrast_palette_applies_light_and_dark_themes() {
        let _graphics = crate::manager::lock_for_test();
        unsafe {
            lvgl::lv_init();
            let display = lvgl::lv_display_create(320, 240);
            initialize_display(display).unwrap();

            for is_dark in [false, true] {
                update_display(display, is_dark);
                let active = *lvgl::lv_theme_shadcn_get_palette(display);
                let expected = palette(is_dark);
                assert_eq!(active.dark, is_dark);
                assert!(lvgl::lv_color_eq(active.background, expected.background));
                assert!(lvgl::lv_color_eq(active.foreground, expected.foreground));
                assert!(lvgl::lv_color_eq(active.primary, expected.primary));
                assert!(lvgl::lv_color_eq(active.primary_fg, expected.primary_fg));
                assert!(lvgl::lv_color_eq(active.secondary, expected.secondary));
                assert!(lvgl::lv_color_eq(
                    active.secondary_fg,
                    expected.secondary_fg
                ));
                assert!(lvgl::lv_color_eq(active.destructive, expected.destructive));
                assert!(lvgl::lv_color_eq(active.border, expected.border));
                assert!(lvgl::lv_color_eq(active.input, expected.input));
                assert!(lvgl::lv_color_eq(active.ring, expected.ring));
            }

            lvgl::lv_display_delete(display);
            lvgl::lv_deinit();
        }
    }
}
