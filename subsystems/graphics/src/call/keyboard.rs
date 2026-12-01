//! The keyboard to textarea link, kept valid while both objects live.
//!
//! LVGL stores the raw textarea pointer in the keyboard and never clears it
//! when the textarea is deleted, so a later key press or relink would read
//! and write freed memory. While a link exists, [`set_textarea`] installs a
//! pair of `LV_EVENT_DELETE` callbacks: one on the textarea that clears the
//! keyboard that holds it, and one on the keyboard that drops the textarea's
//! callback. LVGL sends `LV_EVENT_DELETE` before it frees an object, and it
//! does so for every descendant of a deleted ancestor too, so both sides
//! detach while they are still valid. Objects that are not linked carry no
//! callback.

use core::ptr;

use crate::lvgl::{
    lv_event_code_t_LV_EVENT_DELETE, lv_event_get_target_obj, lv_event_get_user_data, lv_event_t,
    lv_keyboard_get_textarea, lv_keyboard_set_textarea, lv_obj_add_event_cb,
    lv_obj_remove_event_cb_with_user_data, lv_obj_t,
};

/// Point `keyboard` at `textarea`, or at nothing when `textarea` is null, and
/// keep the paired delete callbacks in step with the link. Relinking removes
/// the previous pair first, so a keyboard holds at most one textarea and one
/// callback pair, and several keyboards may share one textarea.
///
/// # Safety
/// The graphics lock is held and both pointers are live objects of the
/// caller's session.
pub(super) unsafe fn set_textarea(keyboard: *mut lv_obj_t, textarea: *mut lv_obj_t) {
    // SAFETY: the caller guarantees both objects are live and the lock is held.
    unsafe {
        let previous = lv_keyboard_get_textarea(keyboard);
        if !previous.is_null() {
            lv_obj_remove_event_cb_with_user_data(
                previous,
                Some(textarea_deleted),
                keyboard.cast(),
            );
            lv_obj_remove_event_cb_with_user_data(
                keyboard,
                Some(keyboard_deleted),
                previous.cast(),
            );
        }
        if !textarea.is_null() {
            lv_obj_add_event_cb(
                textarea,
                Some(textarea_deleted),
                lv_event_code_t_LV_EVENT_DELETE,
                keyboard.cast(),
            );
            lv_obj_add_event_cb(
                keyboard,
                Some(keyboard_deleted),
                lv_event_code_t_LV_EVENT_DELETE,
                textarea.cast(),
            );
        }
        lv_keyboard_set_textarea(keyboard, textarea);
    }
}

/// The textarea is being deleted: clear it from the keyboard that holds it
/// and drop that keyboard's own delete callback. The callback's user data is
/// the keyboard; the event target is the textarea.
unsafe extern "C" fn textarea_deleted(event: *mut lv_event_t) {
    // SAFETY: LVGL calls this with a live event whose user data was installed
    // by `set_textarea`; both objects still exist while DELETE is delivered.
    unsafe {
        let keyboard = lv_event_get_user_data(event).cast::<lv_obj_t>();
        let textarea = lv_event_get_target_obj(event);
        if keyboard.is_null() || textarea.is_null() {
            return;
        }
        lv_keyboard_set_textarea(keyboard, ptr::null_mut());
        lv_obj_remove_event_cb_with_user_data(keyboard, Some(keyboard_deleted), textarea.cast());
    }
}

/// The keyboard is being deleted: drop the textarea's delete callback, whose
/// user data pointed at this keyboard. The callback's user data is the
/// textarea; the event target is the keyboard.
unsafe extern "C" fn keyboard_deleted(event: *mut lv_event_t) {
    // SAFETY: as in `textarea_deleted`.
    unsafe {
        let textarea = lv_event_get_user_data(event).cast::<lv_obj_t>();
        let keyboard = lv_event_get_target_obj(event);
        if textarea.is_null() || keyboard.is_null() {
            return;
        }
        lv_obj_remove_event_cb_with_user_data(textarea, Some(textarea_deleted), keyboard.cast());
    }
}
