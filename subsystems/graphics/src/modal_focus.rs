use alloc::{boxed::Box, vec::Vec};
use core::{cell::Cell, ptr};

#[cfg(feature = "file_browser")]
use lvgl_rust::Obj;

use crate::{Error, InputGroup, Result, input_group::SavedGroup, lvgl};

const MAX_INPUTS: usize = 8;

struct SavedInput {
    device: Cell<*mut lvgl::lv_indev_t>,
    previous: SavedGroup,
}

/// Keep keypad and encoder focus inside a modal until it closes.
///
/// The default value owns nothing, as after `release`.
#[derive(Default)]
pub(crate) struct ModalFocus {
    group: Option<InputGroup>,
    inputs: Box<[SavedInput]>,
}

impl ModalFocus {
    /// The caller must hold the graphics lock until the modal owns this value.
    pub(crate) unsafe fn capture() -> Result<Self> {
        let mut inputs = Vec::new();
        // SAFETY: LVGL owns the live input list. The graphics lock protects it.
        unsafe {
            let mut device = lvgl::lv_indev_get_next(ptr::null_mut());
            while !device.is_null() {
                if matches!(
                    lvgl::lv_indev_get_type(device),
                    lvgl::lv_indev_type_t_LV_INDEV_TYPE_KEYPAD
                        | lvgl::lv_indev_type_t_LV_INDEV_TYPE_ENCODER
                ) {
                    if inputs.len() == MAX_INPUTS {
                        return Err(Error::NotAvailable);
                    }
                    inputs.try_reserve(1).map_err(|_| Error::OutOfMemory)?;
                    inputs.push(SavedInput {
                        device: Cell::new(device),
                        previous: SavedGroup::capture(lvgl::lv_indev_get_group(device)),
                    });
                }
                device = lvgl::lv_indev_get_next(device);
            }

            let modal = Self {
                group: Some(InputGroup::create_locked()?),
                inputs: inputs.into_boxed_slice(),
            };
            for input in &modal.inputs {
                if lvgl::lv_indev_add_event_cb(
                    input.device.get(),
                    Some(device_deleted),
                    lvgl::lv_event_code_t_LV_EVENT_DELETE,
                    ptr::from_ref(input).cast_mut().cast(),
                )
                .is_null()
                {
                    return Err(Error::OutOfMemory);
                }
            }
            Ok(modal)
        }
    }

    pub(crate) fn group(&self) -> *mut lvgl::lv_group_t {
        self.group
            .as_ref()
            .map_or(ptr::null_mut(), InputGroup::as_ptr)
    }

    /// The graphics lock must be held.
    pub(crate) unsafe fn activate(&self) {
        for input in &self.inputs {
            let device = input.device.get();
            if !device.is_null() {
                // SAFETY: the delete callback clears the pointer before LVGL frees the device.
                unsafe { lvgl::lv_indev_set_group(device, self.group()) };
            }
        }
    }

    pub(crate) fn release(&mut self) {
        let Some(group) = self.group.take() else {
            return;
        };
        // SAFETY: owners release a modal under the graphics lock, including in delete callbacks.
        unsafe {
            for input in &self.inputs {
                let device = input.device.get();
                if device.is_null() {
                    continue;
                }
                lvgl::lv_indev_remove_event_cb_with_user_data(
                    device,
                    Some(device_deleted),
                    ptr::from_ref(input).cast_mut().cast(),
                );
                if lvgl::lv_indev_get_group(device) == group.as_ptr() {
                    lvgl::lv_indev_set_group(device, input.previous.resolve());
                }
            }
            group.delete_locked();
        }
        self.inputs = Box::default();
    }
}

/// Put `controls` in `group`, in this focus order.
///
/// The caller must pass a live group or null and hold the graphics lock. This call can send
/// focus events.
#[cfg(feature = "file_browser")]
pub(crate) unsafe fn set_controls(group: *mut lvgl::lv_group_t, controls: &[&Obj]) {
    if group.is_null() {
        return;
    }
    // SAFETY: the group is live and the control views prove the graphics lock is held.
    unsafe {
        lvgl::lv_group_remove_all_objs(group);
        for control in controls {
            lvgl::lv_group_add_obj(group, control.as_ptr());
        }
    }
}

/// Move focus and return the focused object. The caller must pass a live group or null and
/// hold the graphics lock. This call can send focus events.
#[cfg(feature = "file_browser")]
pub(crate) unsafe fn step_focus(group: *mut lvgl::lv_group_t, next: bool) -> *mut lvgl::lv_obj_t {
    if group.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the file browser calls this in a graphics session.
    unsafe {
        if next {
            lvgl::lv_group_focus_next(group);
        } else {
            lvgl::lv_group_focus_prev(group);
        }
        lvgl::lv_group_get_focused(group)
    }
}

/// The focused object of `group`, or null. The caller must pass a live group or null and hold
/// the graphics lock.
#[cfg(feature = "file_browser")]
pub(crate) unsafe fn focused_control(group: *mut lvgl::lv_group_t) -> *mut lvgl::lv_obj_t {
    if group.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the file browser calls this in a graphics session.
    unsafe { lvgl::lv_group_get_focused(group) }
}

impl Drop for ModalFocus {
    fn drop(&mut self) {
        self.release();
    }
}

unsafe extern "C" fn device_deleted(event: *mut lvgl::lv_event_t) {
    // SAFETY: the descriptor is removed before the saved input storage is freed.
    let input = unsafe { &*lvgl::lv_event_get_user_data(event).cast::<SavedInput>() };
    input.device.set(ptr::null_mut());
}
