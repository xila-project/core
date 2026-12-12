//! LVGL formats text with `lv_snprintf` and `lv_vsnprintf` (`c/format.c`),
//! which forward to the C library `vsnprintf` (xila-project/core#1218).
#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use core::ffi::{CStr, c_int, c_ulong};
use graphics::lvgl;

#[test]
fn label_text_is_formatted() {
    let _lvgl = testing_support::lock_lvgl();
    unsafe {
        lvgl::lv_init();
        let display = lvgl::lv_display_create(320, 240);
        let screen = lvgl::lv_display_get_screen_active(display);
        let label = lvgl::lv_label_create(screen);

        lvgl::lv_label_set_text_fmt(
            label,
            c"%s %d%% [%-4lu] %02x".as_ptr(),
            c"Battery".as_ptr(),
            87 as c_int,
            7 as c_ulong,
            10 as c_int,
        );
        let text = CStr::from_ptr(lvgl::lv_label_get_text(label));
        assert_eq!(text, c"Battery 87% [7   ] 0a");

        // A spinbox formats its digits with `lv_snprintf`.
        let spinbox = lvgl::lv_spinbox_create(screen);
        lvgl::lv_spinbox_set_digit_format(spinbox, 4, 2);
        lvgl::lv_spinbox_set_range(spinbox, -9999, 9999);
        lvgl::lv_spinbox_set_value(spinbox, -1234);
        let text = CStr::from_ptr(lvgl::lv_textarea_get_text(spinbox));
        assert_eq!(text, c"-12.34");

        lvgl::lv_display_delete(display);
        lvgl::lv_deinit();
    }
}
