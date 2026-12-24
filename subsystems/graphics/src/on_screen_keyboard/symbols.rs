//! The page of digits and signs. It is the page of LVGL with the backquote,
//! the tilde, the caret and the pipe, which a shell command needs.
//!
//! LVGL keeps its keyboard maps in one table, so all keyboards show this page.
//! The number of rows does not change.

use core::ffi::{CStr, c_char};

use crate::{
    lvgl::{self, lv_buttonmatrix_ctrl_t, lv_obj_t},
    symbol::{self, BACKSPACE},
};

const fn text(text: &CStr) -> *const c_char {
    text.as_ptr()
}

struct Map([*const c_char; 48]);

// SAFETY: the map is constant data and its pointers refer to string literals.
unsafe impl Sync for Map {}

#[rustfmt::skip]
static MAP: Map = Map([
    text(c"1"), text(c"2"), text(c"3"), text(c"4"), text(c"5"), text(c"6"), text(c"7"),
    text(c"8"), text(c"9"), text(c"0"), text(c"`"), text(c"~"), BACKSPACE.as_ptr(), text(c"\n"),
    text(c"abc"), text(c"+"), text(c"&"), text(c"/"), text(c"*"), text(c"="), text(c"%"),
    text(c"!"), text(c"?"), text(c"#"), text(c"<"), text(c">"), text(c"^"), text(c"\n"),
    text(c"\\"), text(c"|"), text(c"@"), text(c"$"), text(c"("), text(c")"), text(c"{"),
    text(c"}"), text(c"["), text(c"]"), text(c";"), text(c"\""), text(c"'"), text(c"\n"),
    symbol::KEYBOARD.as_ptr(), symbol::LEFT.as_ptr(), text(c" "), symbol::RIGHT.as_ptr(),
    symbol::OK.as_ptr(), text(c""),
]);

/// A key that types a character. It shows a popover when the keyboard has them.
const KEY: lv_buttonmatrix_ctrl_t = lvgl::lv_buttonmatrix_ctrl_t_LV_BUTTONMATRIX_CTRL_POPOVER | 1;
const COLORED: lv_buttonmatrix_ctrl_t = lvgl::lv_buttonmatrix_ctrl_t_LV_BUTTONMATRIX_CTRL_CHECKED;
/// A key that acts once, when the finger leaves it.
const ONCE: lv_buttonmatrix_ctrl_t = COLORED
    | lvgl::lv_buttonmatrix_ctrl_t_LV_BUTTONMATRIX_CTRL_CLICK_TRIG
    | lvgl::lv_buttonmatrix_ctrl_t_LV_BUTTONMATRIX_CTRL_NO_REPEAT;

/// One control for each key of [`MAP`], with the widths of the LVGL page.
static CONTROLS: [lv_buttonmatrix_ctrl_t; 44] = {
    let mut controls = [KEY; 44];
    // Backspace, then the key of the letters.
    controls[12] = COLORED | 2;
    controls[13] = ONCE | 2;
    // Hide, left, space, right and accept.
    controls[39] = ONCE | 2;
    controls[40] = COLORED | 2;
    controls[41] = 6;
    controls[42] = COLORED | 2;
    controls[43] = ONCE | 2;
    controls
};

/// Replace the page of digits and signs of LVGL.
///
/// LVGL also shows the page of the present mode again, so a caller sets its own
/// letter pages after this call.
///
/// # Safety
///
/// The caller holds the graphics lock and `keyboard` is a live keyboard.
pub(super) unsafe fn install(keyboard: *mut lv_obj_t) {
    // SAFETY: the map and the controls are static, as LVGL keeps the pointers.
    unsafe {
        lvgl::lv_keyboard_set_map(
            keyboard,
            lvgl::lv_keyboard_mode_t_LV_KEYBOARD_MODE_SPECIAL,
            MAP.0.as_ptr(),
            CONTROLS.as_ptr(),
        );
    }
}
