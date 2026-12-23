use crate::lvgl;

// The build generates one glyph set, so the font symbols have fixed names.
// `include/lv_conf.h` names `xila_font_medium` as the LVGL default font.
unsafe extern "C" {
    static xila_font_small: lvgl::lv_font_t;
    static xila_font_medium: lvgl::lv_font_t;
    static xila_font_large: lvgl::lv_font_t;
    static xila_font_extra_large: lvgl::lv_font_t;
    static xila_font_monospace_small: lvgl::lv_font_t;
    static xila_font_monospace_medium: lvgl::lv_font_t;
}

pub const fn get_font_small() -> &'static lvgl::lv_font_t {
    unsafe { &xila_font_small }
}

pub const fn get_font_medium() -> &'static lvgl::lv_font_t {
    unsafe { &xila_font_medium }
}

pub const fn get_font_large() -> &'static lvgl::lv_font_t {
    unsafe { &xila_font_large }
}

pub const fn get_font_extra_large() -> &'static lvgl::lv_font_t {
    unsafe { &xila_font_extra_large }
}

pub const fn get_font_monospace_small() -> &'static lvgl::lv_font_t {
    unsafe { &xila_font_monospace_small }
}

pub const fn get_font_monospace_medium() -> &'static lvgl::lv_font_t {
    unsafe { &xila_font_monospace_medium }
}
