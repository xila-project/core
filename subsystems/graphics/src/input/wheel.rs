use core::ptr;

use crate::lvgl;

use super::{InputData, State};

// Three lines at the Core default font size of 14 pixels.
const PIXELS_PER_WHEEL_STEP: i32 = 42;

/// Scroll a widget or deliver the unhandled steps to the display.
///
/// # Safety
///
/// Hold the graphics lock and pass a live LVGL pointer device.
pub(super) unsafe fn scroll(input_device: *mut lvgl::lv_indev_t, data: &InputData) {
    // SAFETY: the graphics lock protects the input device, display and object tree.
    unsafe {
        let display = lvgl::lv_indev_get_display(input_device);
        if display.is_null() {
            return;
        }

        let mut point = lvgl::lv_point_t {
            x: i32::from(data.point.x),
            y: i32::from(data.point.y),
        };
        if lvgl::lv_indev_get_ccw(input_device) {
            lvgl::lv_display_rotate_point_ccw(display, &mut point);
        } else {
            lvgl::lv_display_rotate_point(display, &mut point);
        }

        // Match LVGL pointer hit testing, starting with the frontmost layer.
        let mut target = ptr::null_mut();
        for root in [
            lvgl::lv_display_get_layer_sys(display),
            lvgl::lv_display_get_layer_top(display),
            lvgl::lv_display_get_screen_active(display),
            lvgl::lv_display_get_layer_bottom(display),
        ] {
            target = lvgl::lv_indev_search_obj(root, &mut point);
            if !target.is_null() {
                break;
            }
        }
        let mut steps = i32::from(data.wheel_delta);
        let distance = steps * PIXELS_PER_WHEEL_STEP;
        let direction = if distance > 0 {
            lvgl::lv_dir_t_LV_DIR_TOP
        } else {
            lvgl::lv_dir_t_LV_DIR_BOTTOM
        };

        while !target.is_null() {
            if lvgl::lv_obj_is_scrollable(target)
                && lvgl::lv_obj_get_scroll_dir(target) & direction != 0
            {
                let remaining = if distance > 0 {
                    lvgl::lv_obj_get_scroll_top(target)
                } else {
                    lvgl::lv_obj_get_scroll_bottom(target)
                };
                if remaining > 0 {
                    let distance = distance.clamp(-remaining, remaining);
                    if *data.get_touch() == State::Pressed
                        || lvgl::lv_indev_get_state(input_device)
                            == lvgl::lv_indev_state_t_LV_INDEV_STATE_PRESSED
                    {
                        // A scroll can bind the pressed row to a different entry.
                        lvgl::lv_indev_wait_release(input_device);
                    }
                    lvgl::lv_obj_scroll_by(target, 0, distance, false);
                    return;
                }
            }
            target = lvgl::lv_obj_get_parent(target);
        }

        // Let the shell use steps that no widget can scroll.
        lvgl::lv_display_send_event(
            display,
            lvgl::lv_event_code_t_LV_EVENT_ROTARY,
            ptr::from_mut(&mut steps).cast(),
        );
    }
}
