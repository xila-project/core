//! The supported guest ABI: which catalog calls the executor implements, their
//! argument types and result kinds, and how each one is adapted.
//!
//! Core's build script generates the executor's call table from this list, and
//! guest bindings select the same calls, so both sides share one declaration.
//! The declaration assigns every public identifier explicitly.

use crate::registry::{
    AdapterRule, AutoObjectScalar, GraphicsRegistry, KindTable, ObjectOperation, StyleValue,
};
use crate::{CallCatalog, GeneratorError};

/// Name, argument types, result kind, C return type, identifier and feature group.
pub type Declaration = (
    &'static str,
    &'static [&'static str],
    &'static str,
    Option<&'static str>,
    u32,
    &'static str,
);

/// Calls that match the LVGL C API, in the order they were first exposed.
#[rustfmt::skip]
pub const SUPPORTED: &[Declaration] = &[
    ("abi_information", &["*mut u8", "u32", "*mut u32"], "None", None, 61490, "graphics"),
    ("window_create", &[], "Handle", Some("*mut lv_obj_t"), 1037, "graphics"),
    ("file_picker_create", &["*mut lv_obj_t", "u32", "*const core::ffi::c_char"], "Handle", Some("*mut lv_obj_t"), 61485, "file_browser"),
    ("file_picker_reset", &["*mut lv_obj_t", "u32", "*const core::ffi::c_char"], "None", None, 61488, "file_browser"),
    ("file_picker_get_status", &["*mut lv_obj_t"], "U32", Some("u32"), 61486, "file_browser"),
    ("file_picker_get_path", &["*mut lv_obj_t", "*mut i8", "u32", "*mut u32"], "None", None, 61487, "file_browser"),
    ("window_set_icon", &["*mut lv_obj_t", "*const core::ffi::c_char", "lv_color_t"], "None", None, 1042, "graphics"),
    ("window_pop_event", &["*mut lv_obj_t", "u32", "*mut u8", "u32", "*mut u32"], "None", None, 61491, "graphics"),
    ("window_wait_event", &["*mut lv_obj_t", "u32"], "None", None, 61492, "graphics"),
    ("percentage", &["i32"], "I32", Some("i32"), 1034, "graphics"),
    ("object_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 248, "graphics"),
    ("object_delete", &["u32"], "None", None, 1033, "graphics"),
    ("object_set_flex_flow", &["*mut lv_obj_t", "lv_flex_flow_t"], "None", None, 554, "graphics"),
    ("object_set_flex_grow", &["*mut lv_obj_t", "u8"], "None", None, 555, "graphics"),
    ("object_set_height", &["*mut lv_obj_t", "i32"], "None", None, 564, "graphics"),
    ("object_set_width", &["*mut lv_obj_t", "i32"], "None", None, 736, "graphics"),
    ("object_set_size", &["*mut lv_obj_t", "i32", "i32"], "None", None, 591, "graphics"),
    ("object_set_pos", &["*mut lv_obj_t", "i32", "i32"], "None", None, 572, "graphics"),
    ("object_get_x", &["*const lv_obj_t"], "I32", Some("i32"), 443, "graphics"),
    ("object_get_y", &["*const lv_obj_t"], "I32", Some("i32"), 446, "graphics"),
    ("object_get_width", &["*const lv_obj_t"], "I32", Some("i32"), 442, "graphics"),
    ("object_get_height", &["*const lv_obj_t"], "I32", Some("i32"), 266, "graphics"),
    ("object_align", &["*mut lv_obj_t", "lv_align_t", "i32", "i32"], "None", None, 236, "graphics"),
    ("object_update_layout", &["*const lv_obj_t"], "None", None, 753, "graphics"),
    ("object_set_flex_align", &["*mut lv_obj_t", "lv_flex_align_t", "lv_flex_align_t", "lv_flex_align_t"], "None", None, 553, "graphics"),
    ("object_set_layout", &["*mut lv_obj_t", "u32"], "None", None, 568, "graphics"),
    ("object_set_grid_dsc_array", &["*mut lv_obj_t", "*const i32", "*const i32"], "None", None, 563, "graphics"),
    ("object_set_grid_align", &["*mut lv_obj_t", "lv_grid_align_t", "lv_grid_align_t"], "None", None, 561, "graphics"),
    ("object_set_grid_cell", &["*mut lv_obj_t", "lv_grid_align_t", "i32", "i32", "lv_grid_align_t", "i32", "i32"], "None", None, 562, "graphics"),
    ("grid_fr", &["u8"], "I32", Some("i32"), 61446, "graphics"),
    ("object_add_state", &["*mut lv_obj_t", "lv_state_t"], "None", None, 234, "graphics"),
    ("object_get_state", &["*const lv_obj_t"], "U32", Some("lv_state_t"), 288, "graphics"),
    ("button_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 28, "graphics"),
    ("checkbox_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 100, "graphics"),
    ("checkbox_set_text", &["*mut lv_obj_t", "*const core::ffi::c_char"], "None", None, 102, "graphics"),
    ("tabview_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 980, "graphics"),
    ("tabview_add_tab", &["*mut lv_obj_t", "*const core::ffi::c_char"], "Handle", Some("*mut lv_obj_t"), 979, "graphics"),
    ("tabview_get_tab_active", &["*mut lv_obj_t"], "U32", Some("u32"), 982, "graphics"),
    ("object_add_flag", &["*mut lv_obj_t", "lv_obj_flag_t"], "None", None, 232, "graphics"),
    ("label_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 160, "graphics"),
    ("label_set_text", &["*mut lv_obj_t", "*const core::ffi::c_char"], "None", None, 175, "graphics"),
    ("buttonmatrix_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 31, "graphics"),
    ("buttonmatrix_set_map", &["*mut lv_obj_t", "*const *const core::ffi::c_char"], "None", None, 40, "graphics"),
    ("buttonmatrix_get_selected_button", &["*const lv_obj_t"], "U32", Some("u32"), 34, "graphics"),
    ("arc_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 1, "graphics"),
    ("slider_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 776, "graphics"),
    ("object_remove_state", &["*mut lv_obj_t", "lv_state_t"], "None", None, 520, "graphics"),
    ("dropdown_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 139, "graphics"),
    ("dropdown_set_options", &["*mut lv_obj_t", "*const core::ffi::c_char"], "None", None, 153, "graphics"),
    ("dropdown_set_selected", &["*mut lv_obj_t", "u32"], "None", None, 155, "graphics"),
    ("dropdown_get_selected", &["*const lv_obj_t"], "U32", Some("u32"), 145, "graphics"),
    ("dropdown_get_option_count", &["*const lv_obj_t"], "U32", Some("u32"), 142, "graphics"),
    ("dropdown_set_selected_highlight", &["*mut lv_obj_t", "bool"], "None", None, 156, "graphics"),
    ("dropdown_open", &["*mut lv_obj_t"], "None", None, 151, "graphics"),
    ("dropdown_close", &["*mut lv_obj_t"], "None", None, 138, "graphics"),
    ("roller_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 763, "graphics"),
    ("roller_set_options", &["*mut lv_obj_t", "*const core::ffi::c_char", "lv_roller_mode_t"], "None", None, 769, "graphics"),
    ("roller_set_selected", &["*mut lv_obj_t", "u32", "lv_anim_enable_t"], "None", None, 770, "graphics"),
    ("roller_get_selected", &["*const lv_obj_t"], "U32", Some("u32"), 767, "graphics"),
    ("roller_get_option_count", &["*const lv_obj_t"], "U32", Some("u32"), 764, "graphics"),
    ("roller_set_visible_row_count", &["*mut lv_obj_t", "u32"], "None", None, 772, "graphics"),
    ("calendar_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 45, "graphics"),
    ("calendar_set_month_shown", &["*mut lv_obj_t", "u32", "u32"], "None", None, 55, "graphics"),
    ("spinbox_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 792, "graphics"),
    ("spinbox_set_range", &["*mut lv_obj_t", "i32", "i32"], "None", None, 810, "graphics"),
    ("spinbox_set_value", &["*mut lv_obj_t", "i32"], "None", None, 813, "graphics"),
    ("spinbox_get_value", &["*mut lv_obj_t"], "I32", Some("i32"), 801, "graphics"),
    ("spinbox_set_step", &["*mut lv_obj_t", "u32"], "None", None, 812, "graphics"),
    ("spinbox_set_digit_format", &["*mut lv_obj_t", "u32", "u32"], "None", None, 806, "graphics"),
    ("spinbox_set_rollover", &["*mut lv_obj_t", "bool"], "None", None, 811, "graphics"),
    ("spinbox_increment", &["*mut lv_obj_t"], "None", None, 802, "graphics"),
    ("spinbox_decrement", &["*mut lv_obj_t"], "None", None, 793, "graphics"),
    ("chart_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 63, "graphics"),
    ("chart_set_type", &["*mut lv_obj_t", "lv_chart_type_t"], "None", None, 96, "graphics"),
    ("chart_set_point_count", &["*mut lv_obj_t", "u32"], "None", None, 88, "graphics"),
    ("chart_set_axis_range", &["*mut lv_obj_t", "lv_chart_axis_t", "i32", "i32"], "None", None, 83, "graphics"),
    ("line_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 188, "graphics"),
    ("line_set_points", &["*mut lv_obj_t", "*const lv_point_precise_t", "u32"], "None", None, 194, "graphics"),
    ("line_set_y_invert", &["*mut lv_obj_t", "bool"], "None", None, 196, "graphics"),
    ("tileview_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 1029, "graphics"),
    ("tileview_add_tile", &["*mut lv_obj_t", "u8", "u8", "lv_dir_t"], "Handle", Some("*mut lv_obj_t"), 1028, "graphics"),
    ("tileview_set_tile", &["*mut lv_obj_t", "*mut lv_obj_t", "lv_anim_enable_t"], "None", None, 1031, "graphics"),
    ("tileview_get_tile_active", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 1030, "graphics"),
];

/// Xila helpers and widgets added after the first ABI, in append order.
#[rustfmt::skip]
pub const EXTRA: &[Declaration] = &[
    ("object_set_padding", &["*mut lv_obj_t", "i32"], "None", None, 61445, "graphics"),
    ("indexed_canvas_create", &["*mut lv_obj_t", "u16", "u16"], "Handle", Some("*mut lv_obj_t"), 61440, "graphics"),
    ("indexed_canvas_set_pixels", &["*mut lv_obj_t", "*const u8", "u32", "*const u32", "u32"], "None", None, 61441, "graphics"),
    ("textarea_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 994, "graphics"),
    ("textarea_set_one_line", &["*mut lv_obj_t", "bool"], "None", None, 1020, "graphics"),
    ("textarea_set_text", &["*mut lv_obj_t", "*const core::ffi::c_char"], "None", None, 1025, "graphics"),
    ("textarea_set_max_length", &["*mut lv_obj_t", "u32"], "None", None, 1019, "graphics"),
    ("textarea_get_text", &["*mut lv_obj_t", "*mut i8", "u32", "*mut u32"], "None", None, 1035, "graphics"),
    ("textarea_get_password_mode", &["*const lv_obj_t"], "U32", Some("bool"), 1009, "graphics"),
    ("textarea_set_password_mode", &["*mut lv_obj_t", "bool"], "None", None, 1022, "graphics"),
    ("textarea_set_password_show_time", &["*mut lv_obj_t", "u32"], "None", None, 1023, "graphics"),
    ("textarea_set_password_bullet", &["*mut lv_obj_t", "*const core::ffi::c_char"], "None", None, 1021, "graphics"),
    ("keyboard_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 61443, "graphics"),
    ("keyboard_set_textarea", &["*mut lv_obj_t", "*mut lv_obj_t"], "None", None, 61444, "graphics"),
    ("object_remove_flag", &["*mut lv_obj_t", "lv_obj_flag_t"], "None", None, 518, "graphics"),
    ("object_set_background", &["*mut lv_obj_t", "u32", "u8", "u32"], "None", None, 61447, "graphics"),
    ("object_set_text_color", &["*mut lv_obj_t", "u32", "u32"], "None", None, 61448, "graphics"),
    ("object_set_border", &["*mut lv_obj_t", "u32", "i32", "u32", "u32"], "None", None, 61449, "graphics"),
    ("object_set_radius", &["*mut lv_obj_t", "i32", "u32"], "None", None, 61450, "graphics"),
    ("object_set_text_align", &["*mut lv_obj_t", "u32", "u32"], "None", None, 61451, "graphics"),
    ("object_set_font", &["*mut lv_obj_t", "u32", "u32"], "None", None, 61452, "graphics"),
    ("object_set_surface", &["*mut lv_obj_t", "u32"], "None", None, 61453, "graphics"),
    ("object_set_min_max_size", &["*mut lv_obj_t", "i32", "i32", "i32", "i32", "u32"], "None", None, 61454, "graphics"),
    ("bar_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 61455, "graphics"),
    ("switch_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 61456, "graphics"),
    ("spinner_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 61457, "graphics"),
    ("led_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 180, "graphics"),
    ("led_set_brightness", &["*mut lv_obj_t", "u8"], "None", None, 185, "graphics"),
    ("led_on", &["*mut lv_obj_t"], "None", None, 184, "graphics"),
    ("led_off", &["*mut lv_obj_t"], "None", None, 183, "graphics"),
    ("led_toggle", &["*mut lv_obj_t"], "None", None, 187, "graphics"),
    ("range_set_range", &["*mut lv_obj_t", "i32", "i32"], "None", None, 61458, "graphics"),
    ("range_set_value", &["*mut lv_obj_t", "i32", "bool"], "None", None, 61459, "graphics"),
    ("range_get_value", &["*const lv_obj_t"], "I32", Some("i32"), 61460, "graphics"),
    ("range_get_start_value", &["*const lv_obj_t"], "I32", Some("i32"), 61461, "graphics"),
    ("range_set_mode", &["*mut lv_obj_t", "u32"], "None", None, 61462, "graphics"),
    ("range_set_orientation", &["*mut lv_obj_t", "u32"], "None", None, 61463, "graphics"),
    ("spinner_set_animation", &["*mut lv_obj_t", "u32", "u32"], "None", None, 61464, "graphics"),
    ("spinner_get_animation_duration", &["*const lv_obj_t"], "U32", Some("u32"), 61465, "graphics"),
    ("spinner_get_arc_sweep", &["*const lv_obj_t"], "U32", Some("u32"), 61466, "graphics"),
    ("dropdown_get_selected_string", &["*mut lv_obj_t", "*mut i8", "u32", "*mut u32"], "None", None, 61467, "graphics"),
    ("roller_get_selected_string", &["*mut lv_obj_t", "*mut i8", "u32", "*mut u32"], "None", None, 61468, "graphics"),
    ("dropdown_get_highlight", &["*mut lv_obj_t"], "U32", Some("u32"), 61469, "graphics"),
    ("dropdown_is_open_state", &["*mut lv_obj_t"], "U32", Some("u32"), 61470, "graphics"),
    ("calendar_set_today", &["*mut lv_obj_t", "u32", "u32", "u32"], "None", None, 61471, "graphics"),
    ("calendar_set_highlights", &["*mut lv_obj_t", "*const u8", "u32"], "None", None, 61472, "graphics"),
    ("calendar_get_shown_date", &["*mut lv_obj_t", "*mut u8"], "None", None, 61473, "graphics"),
    ("chart_add_series_slot", &["*mut lv_obj_t", "u32"], "U32", Some("u32"), 61474, "graphics"),
    ("chart_set_values", &["*mut lv_obj_t", "u32", "*const i32", "u32"], "None", None, 61475, "graphics"),
    ("chart_get_value", &["*mut lv_obj_t", "u32", "u32"], "I32", Some("i32"), 61476, "graphics"),
    ("list_add_text_button", &["*mut lv_obj_t", "*const core::ffi::c_char"], "Handle", Some("*mut lv_obj_t"), 61479, "graphics"),
    ("list_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 61477, "graphics"),
    ("list_add_text", &["*mut lv_obj_t", "*const core::ffi::c_char"], "Handle", Some("*mut lv_obj_t"), 61478, "graphics"),
    ("list_set_button_text", &["*mut lv_obj_t", "*mut lv_obj_t", "*const core::ffi::c_char"], "None", None, 61480, "graphics"),
    ("object_set_theme_variant", &["*mut lv_obj_t", "u32"], "None", None, 61481, "graphics"),
    ("object_set_theme_error", &["*mut lv_obj_t", "bool"], "None", None, 61482, "graphics"),
    ("badge_create", &["*mut lv_obj_t", "*const core::ffi::c_char", "u32"], "Handle", Some("*mut lv_obj_t"), 61483, "graphics"),
    ("card_create", &["*mut lv_obj_t"], "Handle", Some("*mut lv_obj_t"), 61484, "graphics"),
    ("window_set_caption", &["*mut lv_obj_t", "*const core::ffi::c_char", "*mut lv_obj_t"], "None", None, 61489, "graphics"),
    ("object_set_text_role", &["*mut lv_obj_t", "u32"], "None", None, 61493, "graphics"),
];

/// Constructors with the `(parent) -> object` shape. Each registers its new
/// object under the given kind; `window_create` has no parent.
const CREATE: &[(&str, &str)] = &[
    ("object_create", "Object"),
    ("label_create", "Label"),
    ("button_create", "Button"),
    ("checkbox_create", "Checkbox"),
    ("tabview_create", "TabView"),
    ("buttonmatrix_create", "ButtonMatrix"),
    ("arc_create", "Arc"),
    ("slider_create", "Slider"),
    ("dropdown_create", "Dropdown"),
    ("roller_create", "Roller"),
    ("calendar_create", "Calendar"),
    ("spinbox_create", "Spinbox"),
    ("chart_create", "Chart"),
    ("line_create", "Line"),
    ("tileview_create", "Tileview"),
    ("textarea_create", "Textarea"),
    ("keyboard_create", "Keyboard"),
    ("bar_create", "Bar"),
    ("switch_create", "Switch"),
    ("spinner_create", "Spinner"),
    ("led_create", "Led"),
    ("list_create", "List"),
];

use ObjectOperation::{
    Call, GetBool, GetI32, GetI32ByKind, GetU32, SetBool, SetEnum, SetEnumByKind, SetMask,
    SetRange, SetRangeByKind, SetStyle, SetText, SetU8, SetU32, SetU32Limit,
};
use StyleValue::{Color, Font};

/// Calls on one object: the object kind they require (`None` for any) and
/// what they do with their words, validated as the operation says. Calls whose
/// validation is specific to them stay in the handwritten match.
const OBJECT: &[(&str, Option<&str>, ObjectOperation)] = &[
    ("object_update_layout", None, Call),
    ("object_set_flex_grow", None, SetU8),
    (
        "object_add_flag",
        None,
        SetU32 {
            min: 0,
            max: u32::MAX,
        },
    ),
    (
        "object_remove_flag",
        None,
        SetU32 {
            min: 0,
            max: u32::MAX,
        },
    ),
    ("object_add_state", None, SetMask { mask: 0xF3FD }),
    ("object_remove_state", None, SetMask { mask: 0xF3FD }),
    ("object_get_state", None, GetU32),
    ("led_on", Some("Led"), Call),
    ("led_off", Some("Led"), Call),
    ("led_toggle", Some("Led"), Call),
    ("led_set_brightness", Some("Led"), SetU8),
    ("spinbox_increment", Some("Spinbox"), Call),
    ("spinbox_decrement", Some("Spinbox"), Call),
    (
        "spinbox_set_step",
        Some("Spinbox"),
        SetU32 {
            min: 1,
            max: 1_000_000,
        },
    ),
    ("spinbox_set_rollover", Some("Spinbox"), SetBool),
    ("spinbox_get_value", Some("Spinbox"), GetI32),
    ("dropdown_open", Some("Dropdown"), Call),
    ("dropdown_close", Some("Dropdown"), Call),
    ("dropdown_set_selected_highlight", Some("Dropdown"), SetBool),
    ("dropdown_get_selected", Some("Dropdown"), GetU32),
    ("dropdown_get_option_count", Some("Dropdown"), GetU32),
    ("dropdown_get_highlight", Some("Dropdown"), GetBool),
    ("dropdown_is_open_state", Some("Dropdown"), GetBool),
    ("roller_get_selected", Some("Roller"), GetU32),
    ("roller_get_option_count", Some("Roller"), GetU32),
    (
        "roller_set_visible_row_count",
        Some("Roller"),
        SetU32 { min: 1, max: 32 },
    ),
    (
        "chart_set_point_count",
        Some("Chart"),
        SetU32 { min: 1, max: 128 },
    ),
    ("line_set_y_invert", Some("Line"), SetBool),
    ("textarea_set_one_line", Some("Textarea"), SetBool),
    ("spinner_get_animation_duration", Some("Spinner"), GetU32),
    ("spinner_get_arc_sweep", Some("Spinner"), GetU32),
    ("tabview_get_tab_active", Some("TabView"), GetU32),
    (
        "buttonmatrix_get_selected_button",
        Some("ButtonMatrix"),
        GetU32,
    ),
    (
        "chart_set_type",
        Some("Chart"),
        SetEnum {
            max: "lv_chart_type_t_LV_CHART_TYPE_SCATTER",
        },
    ),
    (
        "label_set_text",
        Some("Label"),
        SetText {
            limit: "MAX_STRING_BYTES",
        },
    ),
    (
        "checkbox_set_text",
        Some("Checkbox"),
        SetText {
            limit: "MAX_STRING_BYTES",
        },
    ),
    (
        "textarea_set_text",
        Some("Textarea"),
        SetText {
            limit: "MAX_TEXTAREA_BYTES",
        },
    ),
    (
        "textarea_set_max_length",
        Some("Textarea"),
        SetU32Limit { max: 4096 },
    ),
    ("textarea_set_password_mode", Some("Textarea"), SetBool),
    ("textarea_get_password_mode", Some("Textarea"), GetBool),
    (
        "textarea_set_password_show_time",
        Some("Textarea"),
        SetU32 {
            min: 0,
            max: u32::MAX,
        },
    ),
    (
        "textarea_set_password_bullet",
        Some("Textarea"),
        SetText {
            limit: "MAX_STRING_BYTES",
        },
    ),
    ("spinbox_set_range", Some("Spinbox"), SetRange),
    ("object_set_text_color", None, SetStyle(Color)),
    (
        "object_set_radius",
        None,
        SetStyle(StyleValue::I32 { min: 0, max: 1024 }),
    ),
    (
        "object_set_text_align",
        None,
        SetStyle(StyleValue::Enum {
            max: "lv_text_align_t_LV_TEXT_ALIGN_RIGHT",
        }),
    ),
    ("object_set_font", None, SetStyle(Font)),
    ("range_get_value", None, GetI32ByKind(RANGE_VALUE)),
    ("range_get_start_value", None, GetI32ByKind(RANGE_START)),
    (
        "range_set_mode",
        None,
        SetEnumByKind {
            max: 2,
            table: RANGE_MODE,
        },
    ),
    (
        "range_set_orientation",
        None,
        SetEnumByKind {
            max: 2,
            table: RANGE_ORIENTATION,
        },
    ),
    ("range_set_range", None, SetRangeByKind(RANGE_RANGE)),
];

// The widgets behind the `range_*` helpers, each with its LVGL function.
const RANGE_VALUE: KindTable = &[
    ("Arc", "lv_arc_get_value"),
    ("Bar", "lv_bar_get_value"),
    ("Slider", "lv_slider_get_value"),
];
const RANGE_START: KindTable = &[
    ("Bar", "lv_bar_get_start_value"),
    ("Slider", "lv_slider_get_left_value"),
];
const RANGE_MODE: KindTable = &[
    ("Arc", "lv_arc_set_mode"),
    ("Bar", "lv_bar_set_mode"),
    ("Slider", "lv_slider_set_mode"),
];
const RANGE_ORIENTATION: KindTable = &[
    ("Bar", "lv_bar_set_orientation"),
    ("Slider", "lv_slider_set_orientation"),
    ("Switch", "lv_switch_set_orientation"),
];
const RANGE_RANGE: KindTable = &[
    ("Arc", "lv_arc_set_range"),
    ("Bar", "lv_bar_set_range"),
    ("Slider", "lv_slider_set_range"),
];

/// Xila helpers that wrap a differently named LVGL function.
const RENAMED: &[(&str, &str)] = &[
    (
        "spinner_get_animation_duration",
        "lv_spinner_get_anim_duration",
    ),
    (
        "dropdown_get_highlight",
        "lv_dropdown_get_selected_highlight",
    ),
    ("dropdown_is_open_state", "lv_dropdown_is_open"),
    ("object_set_text_color", "lv_obj_set_style_text_color"),
    ("object_set_radius", "lv_obj_set_style_radius"),
    ("object_set_text_align", "lv_obj_set_style_text_align"),
    ("object_set_font", "lv_obj_set_style_text_font"),
];

/// Per-call adapters. A call without a rule is dispatched by the executor's
/// handwritten match.
pub fn adapter_rules() -> Vec<AdapterRule> {
    let mut rules: Vec<AdapterRule> = [
        ("object_set_width", AutoObjectScalar::SetI32),
        ("object_set_height", AutoObjectScalar::SetI32),
        ("object_set_pos", AutoObjectScalar::SetPairI32),
        ("object_set_size", AutoObjectScalar::SetPairI32),
        ("object_get_x", AutoObjectScalar::GetI32),
        ("object_get_y", AutoObjectScalar::GetI32),
        ("object_get_width", AutoObjectScalar::GetI32),
        ("object_get_height", AutoObjectScalar::GetI32),
    ]
    .into_iter()
    .map(|(name, adapter)| AdapterRule::automatic(name, adapter))
    .collect();
    rules.extend(OBJECT.iter().map(|(name, kind, operation)| {
        let native = RENAMED
            .iter()
            .find(|(call, _)| call == name)
            .map(|(_, f)| *f);
        AdapterRule::object(name, *kind, *operation, native)
    }));
    rules.extend(
        CREATE
            .iter()
            .map(|(name, kind)| AdapterRule::create(name, kind)),
    );
    rules.extend(
        [
            ("object_set_grid_dsc_array", "dispatch_grid_tracks"),
            ("object_set_layout", "dispatch_object_set_layout"),
            ("calendar_set_today", "dispatch_calendar_set_today"),
            (
                "calendar_set_highlights",
                "dispatch_calendar_set_highlights",
            ),
            (
                "calendar_get_shown_date",
                "dispatch_calendar_get_shown_date",
            ),
            ("chart_add_series_slot", "dispatch_chart_add_series"),
            ("chart_set_values", "dispatch_chart_set_values"),
            ("chart_get_value", "dispatch_chart_get_value"),
            ("line_set_points", "dispatch_line_set_points"),
            ("list_add_text", "dispatch_list_add_text"),
            ("list_add_text_button", "dispatch_list_add_text_button"),
            ("list_set_button_text", "dispatch_list_set_button_text"),
            ("tileview_add_tile", "dispatch_tileview_add_tile"),
            ("tileview_set_tile", "dispatch_tileview_set_tile"),
            (
                "tileview_get_tile_active",
                "dispatch_tileview_get_tile_active",
            ),
            ("object_set_theme_variant", "dispatch_theme_variant"),
            ("object_set_theme_error", "dispatch_theme_error"),
            ("object_set_text_role", "dispatch_text_role"),
            ("badge_create", "dispatch_badge_create"),
            ("card_create", "dispatch_card_create"),
        ]
        .map(|(name, handler)| AdapterRule::custom(name, handler)),
    );
    rules
}

/// The declaration of a supported call, by catalog name.
pub fn declaration(name: &str) -> Option<&'static Declaration> {
    SUPPORTED
        .iter()
        .chain(EXTRA)
        .find(|declaration| declaration.0 == name)
}

/// The catalog of every call LVGL's bindings export, with stable IDs.
///
/// `bindings` is the Rust source `lvgl_rust_sys` generates for the build
/// target (its `BINDINGS` build metadata, or `_bindgen_raw_src()`).
pub fn catalog(bindings: &str) -> Result<CallCatalog, GeneratorError> {
    crate::guest_constants::validate(bindings)?;
    CallCatalog::parse(bindings)
}

/// Select every supported call from the catalog and check each declaration
/// against the discovered C signature.
pub fn registry(catalog: &CallCatalog) -> Result<GraphicsRegistry<'_>, GeneratorError> {
    validate_declarations()?;
    let names: Vec<_> = SUPPORTED
        .iter()
        .chain(EXTRA)
        .map(|declaration| declaration.0)
        .collect();
    let registry = GraphicsRegistry::new(catalog, &names, &adapter_rules())?;
    for call in registry.calls() {
        let (_, arguments, _, output, _, _) =
            declaration(&call.name).expect("selected from the list");
        call.validate_signature(arguments, *output)?;
    }
    Ok(registry)
}

/// Retired identifiers remain occupied for all minor versions.
pub const RESERVED: &[(u32, &str)] = &[
    (1036, "textarea_get_text_length"),
    (1038, "window_get_event_code"),
    (1039, "window_get_event_target"),
    (1040, "window_next_event"),
    (1041, "window_pop_event"),
    (61442, "window_pop_pointer_event"),
];

/// Stable declaration inventory, including reservations, ordered by identifier.
pub fn frozen_inventory() -> String {
    let mut rows = SUPPORTED
        .iter()
        .chain(EXTRA)
        .map(|(name, arguments, kind, _, id, group)| {
            (*id, *name, *group, *kind, arguments.join(","))
        })
        .chain(
            RESERVED
                .iter()
                .map(|(id, name)| (*id, *name, "reserved", "None", String::new())),
        )
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|row| row.0);
    rows.into_iter()
        .map(|(id, name, group, kind, arguments)| {
            let arguments = if arguments.is_empty() {
                "-"
            } else {
                &arguments
            };
            format!("{id}\t{name}\t{group}\t{kind}\t{arguments}\n")
        })
        .collect()
}

fn validate_declarations() -> Result<(), GeneratorError> {
    use std::collections::BTreeSet;
    let inventory = frozen_inventory();
    let mut identifiers = BTreeSet::new();
    for row in inventory.lines() {
        let identifier = row.split('\t').next().expect("inventory row");
        if !identifiers.insert(identifier.to_string()) {
            return Err(GeneratorError::new(format!(
                "duplicate identifier {identifier}"
            )));
        }
    }
    let rows: BTreeSet<_> = inventory.lines().collect();
    for frozen in include_str!("../tests/fixtures/calls-v1.tsv").lines() {
        if !rows.contains(frozen) {
            let mut fields = frozen.split('\t');
            let id = fields.next().expect("frozen identifier");
            let name = fields.next().expect("frozen name");
            if !rows.contains(format!("{id}\t{name}\treserved\tNone\t-").as_str()) {
                return Err(GeneratorError::new(format!(
                    "changed frozen call entry: {frozen}"
                )));
            }
        }
    }
    Ok(())
}
