//! Shared measurements of an application page.
//!
//! All distances are density-independent pixels: one is a pixel of a display
//! with 160 dots per inch, the unit of the theme. The density comes from the
//! screen driver ([`device::screen::GET_DENSITY`]).

use crate::{
    lvgl,
    theme::{self, Surface},
};

/// The space between the edge of the display and the content.
pub const MARGIN: i32 = 12;
/// The space between two groups of a page.
pub const GAP: i32 = 8;
/// The smallest width of a page that can show two columns.
pub const WIDE: i32 = 600;
/// The largest useful width of a form.
pub const FORM_WIDTH: i32 = 320;

/// Convert density-independent pixels to pixels of the default display.
///
/// # Safety
/// The caller must hold the LVGL lock and a default display must exist.
pub unsafe fn pixels(value: i32) -> i32 {
    // SAFETY: the caller upholds the contract.
    unsafe { lvgl::lv_dpx(value) }
}

/// The width and height of the default display in density-independent pixels.
///
/// # Safety
/// The caller must hold the LVGL lock and a default display must exist.
pub unsafe fn size() -> (i32, i32) {
    // SAFETY: the caller upholds the contract.
    unsafe {
        let display = lvgl::lv_display_get_default();
        let density = lvgl::lv_display_get_dpi(display).max(1);
        (
            lvgl::lv_display_get_horizontal_resolution(display) * 160 / density,
            lvgl::lv_display_get_vertical_resolution(display) * 160 / density,
        )
    }
}

/// Whether the default display can show two columns.
///
/// # Safety
/// The caller must hold the LVGL lock and a default display must exist.
pub unsafe fn is_wide() -> bool {
    // SAFETY: the caller upholds the contract.
    unsafe { size() }.0 >= WIDE
}

/// Make `object` a page: a scrolling column on the background of the theme,
/// with the shared margin and gap at the density of its display.
///
/// # Safety
/// `object` must be live and the caller must hold the LVGL lock.
pub unsafe fn set_up(object: *mut lvgl::lv_obj_t) {
    // SAFETY: the caller upholds the contract.
    unsafe {
        let display = lvgl::lv_obj_get_display(object);
        theme::set_surface(object, Surface::Background);
        lvgl::lv_obj_set_flex_flow(object, lvgl::lv_flex_flow_t_LV_FLEX_FLOW_COLUMN);
        lvgl::lv_obj_set_style_pad_all(
            object,
            lvgl::lv_display_dpx(display, MARGIN),
            lvgl::LV_STATE_DEFAULT,
        );
        lvgl::lv_obj_set_style_pad_row(
            object,
            lvgl::lv_display_dpx(display, GAP),
            lvgl::LV_STATE_DEFAULT,
        );
    }
}
