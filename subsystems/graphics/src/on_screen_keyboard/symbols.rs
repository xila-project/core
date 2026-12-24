//! The page of digits and signs. It is the page of LVGL with the backquote,
//! the tilde, the caret and the pipe, which a shell command needs.
//!
//! LVGL keeps its keyboard maps in one table, so all keyboards show this page.
//! The number of rows does not change.

use core::ffi::c_char;

use crate::{
    lvgl::{self, lv_buttonmatrix_ctrl_t, lv_obj_t},
    symbol::{self, BACKSPACE},
};

struct Map([*const c_char; 48]);

// SAFETY: the map is constant data and its pointers refer to string literals.
unsafe impl Sync for Map {}

#[rustfmt::skip]
static MAP: Map = Map([
    c"1".as_ptr(), c"2".as_ptr(), c"3".as_ptr(), c"4".as_ptr(), c"5".as_ptr(),
    c"6".as_ptr(), c"7".as_ptr(), c"8".as_ptr(), c"9".as_ptr(), c"0".as_ptr(),
    c"`".as_ptr(), c"~".as_ptr(), BACKSPACE.as_ptr(), c"\n".as_ptr(),
    c"abc".as_ptr(), c"+".as_ptr(), c"&".as_ptr(), c"/".as_ptr(), c"*".as_ptr(),
    c"=".as_ptr(), c"%".as_ptr(), c"!".as_ptr(), c"?".as_ptr(), c"#".as_ptr(),
    c"<".as_ptr(), c">".as_ptr(), c"^".as_ptr(), c"\n".as_ptr(),
    c"\\".as_ptr(), c"|".as_ptr(), c"@".as_ptr(), c"$".as_ptr(), c"(".as_ptr(),
    c")".as_ptr(), c"{".as_ptr(), c"}".as_ptr(), c"[".as_ptr(), c"]".as_ptr(),
    c";".as_ptr(), c"\"".as_ptr(), c"'".as_ptr(), c"\n".as_ptr(),
    symbol::KEYBOARD.as_ptr(), symbol::LEFT.as_ptr(), c" ".as_ptr(), symbol::RIGHT.as_ptr(),
    symbol::OK.as_ptr(), c"".as_ptr(),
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
