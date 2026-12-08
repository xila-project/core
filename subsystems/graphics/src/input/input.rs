use alloc::boxed::Box;
use file_system::DirectCharacterDevice;
#[cfg(feature = "input_injection")]
use portable_atomic_util::Arc;

use core::cell::Cell;
use core::ffi::c_void;

use crate::{Error, Result, lvgl};

#[cfg(feature = "input_injection")]
use super::InputQueue;
use super::{
    InputKind,
    binding::{InputSource, UserData, binding_callback_function},
};

pub struct Input {
    #[allow(dead_code)]
    input_device: *mut lvgl::lv_indev_t,
}

impl Drop for Input {
    fn drop(&mut self) {
        // SAFETY: construction requires the owner to drop this live input
        // under the graphics lock, before LVGL deinitializes.
        unsafe {
            let _ = Box::from_raw(lvgl::lv_indev_get_user_data(self.input_device) as *mut UserData);

            lvgl::lv_indev_delete(self.input_device);

            // User_data will be dropped here.
        }
    }
}

unsafe impl Send for Input {}

unsafe impl Sync for Input {}

impl Input {
    /// Register a physical input device.
    ///
    /// # Safety
    ///
    /// LVGL must be initialized. Hold its lock during registration and
    /// while dropping the returned input. Drop it before LVGL deinitializes.
    pub unsafe fn new(device: &'static dyn DirectCharacterDevice, kind: InputKind) -> Result<Self> {
        // SAFETY: the caller supplies the initialization and lock guarantees.
        unsafe { Self::create(InputSource::Physical(device), kind) }
    }

    /// Register a virtual input device that reads from an injected event queue.
    ///
    /// # Safety
    ///
    /// Same contract as [`Input::new`]. The display must outlive the input device.
    #[cfg(feature = "input_injection")]
    pub(crate) unsafe fn new_virtual(
        queue: Arc<InputQueue>,
        kind: InputKind,
        display: *mut lvgl::lv_display_t,
    ) -> Result<Self> {
        // SAFETY: the caller supplies the initialization and lock guarantees.
        unsafe {
            let input = Self::create(InputSource::Virtual(queue), kind)?;
            lvgl::lv_indev_set_display(input.input_device, display);
            Ok(input)
        }
    }

    unsafe fn create(source: InputSource, kind: InputKind) -> Result<Self> {
        // User data stays allocated until LVGL drops this input device.
        let user_data = Box::new(UserData {
            source,
            events_read: Cell::new(0),
            #[cfg(any(
                feature = "input_injection",
                feature = "pointer_wheel",
                feature = "screen_idle"
            ))]
            kind,
            #[cfg(feature = "screen_idle")]
            last_point: Cell::new(None),
            #[cfg(feature = "screen_idle")]
            swallowing: Cell::new(false),
        });

        // SAFETY: LVGL is initialized and the caller holds the graphics lock.
        let input_device = unsafe {
            let input_device = lvgl::lv_indev_create();
            if input_device.is_null() {
                return Err(Error::OutOfMemory);
            }
            if lvgl::lv_indev_get_read_timer(input_device).is_null() {
                lvgl::lv_indev_delete(input_device);
                return Err(Error::OutOfMemory);
            }
            lvgl::lv_indev_set_type(input_device, kind.into());
            lvgl::lv_indev_set_read_cb(input_device, Some(binding_callback_function));
            lvgl::lv_indev_set_user_data(input_device, Box::into_raw(user_data) as *mut c_void);

            if kind == InputKind::Keypad {
                let group = lvgl::lv_group_get_default();

                lvgl::lv_indev_set_group(input_device, group);
            }

            input_device
        };

        Ok(Self { input_device })
    }
}
