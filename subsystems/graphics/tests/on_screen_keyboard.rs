#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

// LVGL owns process-global state. Keep this test in its own test binary.
#[allow(dead_code, reason = "on_screen_keyboard_layouts.rs tests the layouts")]
#[path = "../src/on_screen_keyboard.rs"]
mod on_screen_keyboard;
use graphics::{lvgl, symbol};

#[test]
fn keyboard_opens_on_click_and_detaches_before_deletion() {
    let _lvgl = testing_support::lock_lvgl();
    use lvgl::{
        lv_align_t_LV_ALIGN_BOTTOM_MID, lv_area_t, lv_buttonmatrix_set_selected_button, lv_deinit,
        lv_display_create, lv_display_get_layer_top, lv_display_get_screen_active,
        lv_event_code_t_LV_EVENT_CLICKED, lv_event_code_t_LV_EVENT_DEFOCUSED,
        lv_event_code_t_LV_EVENT_READY, lv_event_code_t_LV_EVENT_VALUE_CHANGED, lv_group_create,
        lv_group_get_focused, lv_group_set_default, lv_init, lv_keyboard_get_button_text,
        lv_keyboard_get_textarea, lv_keyboard_mode_t_LV_KEYBOARD_MODE_SPECIAL,
        lv_keyboard_set_mode, lv_obj_align, lv_obj_create, lv_obj_delete,
        lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN, lv_obj_get_child, lv_obj_get_child_count,
        lv_obj_get_coords, lv_obj_get_height, lv_obj_has_flag, lv_obj_send_event, lv_obj_set_size,
        lv_pct, lv_screen_load, lv_textarea_create, lv_textarea_get_text, lv_textarea_set_text,
    };
    use on_screen_keyboard::OnScreenKeyboard;
    use std::{ffi::CStr, ptr};

    unsafe {
        lv_init();
        let display = lv_display_create(480, 320);
        let keyboard_state = OnScreenKeyboard::new();
        let screen = lv_display_get_screen_active(display);
        assert!(!on_screen_keyboard::enabled_for(screen));
        keyboard_state.observe(display);
        assert!(on_screen_keyboard::enabled_for(screen));
        let top = lv_display_get_layer_top(display);
        let child_count = lv_obj_get_child_count(top);

        let group = lv_group_create();
        lv_group_set_default(group);
        let window = lv_obj_create(screen);
        lv_obj_set_size(window, lv_pct(100), lv_pct(100));
        let first = lv_textarea_create(window);
        lv_obj_align(first, lv_align_t_LV_ALIGN_BOTTOM_MID, 0, 0);
        assert_eq!(lv_group_get_focused(group), first);
        let second = lv_textarea_create(window);
        keyboard_state.update(display);
        assert_eq!(lv_obj_get_child_count(top), child_count);

        lv_obj_send_event(first, lv_event_code_t_LV_EVENT_CLICKED, ptr::null_mut());
        keyboard_state.update(display);
        let keyboard = lv_obj_get_child(top, -1);
        assert_eq!(lv_obj_get_child_count(top), child_count + 1);
        assert_eq!(lv_keyboard_get_textarea(keyboard), first);
        // Four rows of 40 density-independent pixels at 130 dots per inch.
        assert_eq!(lv_obj_get_height(keyboard), 132);
        let mut field_bounds = lv_area_t::default();
        let mut keyboard_bounds = lv_area_t::default();
        lv_obj_get_coords(first, &mut field_bounds);
        lv_obj_get_coords(keyboard, &mut keyboard_bounds);
        assert!(field_bounds.y2 < keyboard_bounds.y1);

        lv_obj_send_event(first, lv_event_code_t_LV_EVENT_READY, ptr::null_mut());
        keyboard_state.update(display);
        assert!(lv_keyboard_get_textarea(keyboard).is_null());
        assert!(lv_obj_has_flag(keyboard, lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN));

        lv_obj_send_event(first, lv_event_code_t_LV_EVENT_CLICKED, ptr::null_mut());
        keyboard_state.update(display);
        assert_eq!(lv_keyboard_get_textarea(keyboard), first);
        lv_obj_send_event(first, lv_event_code_t_LV_EVENT_DEFOCUSED, ptr::null_mut());
        lv_obj_send_event(second, lv_event_code_t_LV_EVENT_CLICKED, ptr::null_mut());
        keyboard_state.update(display);
        assert_eq!(lv_keyboard_get_textarea(keyboard), second);

        // The symbol page types the characters that a shell command needs.
        lv_keyboard_set_mode(keyboard, lv_keyboard_mode_t_LV_KEYBOARD_MODE_SPECIAL);
        for expected in [c"`", c"~", c"^", c"|"] {
            let key = (0..)
                .map_while(|index| {
                    let text = lv_keyboard_get_button_text(keyboard, index);
                    (!text.is_null()).then(|| (index, CStr::from_ptr(text)))
                })
                .find_map(|(index, text)| (text == expected).then_some(index))
                .unwrap_or_else(|| panic!("no key {expected:?}"));
            lv_textarea_set_text(second, c"".as_ptr());
            lv_buttonmatrix_set_selected_button(keyboard, key);
            lv_obj_send_event(
                keyboard,
                lv_event_code_t_LV_EVENT_VALUE_CHANGED,
                ptr::null_mut(),
            );
            assert_eq!(CStr::from_ptr(lv_textarea_get_text(second)), expected);
        }

        lv_obj_delete(window);
        assert!(lv_keyboard_get_textarea(keyboard).is_null());
        assert!(lv_obj_has_flag(keyboard, lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN));
        keyboard_state.update(display);
        let replacement = lv_obj_create(ptr::null_mut());
        lv_screen_load(replacement);
        let field = lv_textarea_create(replacement);
        lv_obj_send_event(field, lv_event_code_t_LV_EVENT_CLICKED, ptr::null_mut());
        keyboard_state.update(display);
        assert_eq!(lv_keyboard_get_textarea(keyboard), field);
        lv_screen_load(screen);
        lv_obj_delete(replacement);
        assert!(lv_keyboard_get_textarea(keyboard).is_null());
        assert!(lv_obj_has_flag(keyboard, lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN));
        keyboard_state.update(display);

        lv_deinit();
    }
}
