use core::cell::Cell;

use file_system::DirectCharacterDevice;
#[cfg(feature = "input_injection")]
use portable_atomic_util::Arc;

use crate::lvgl;

use super::InputData;
#[cfg(any(feature = "input_injection", feature = "pointer_wheel"))]
use super::InputKind;
#[cfg(feature = "input_injection")]
use super::InputQueue;

// Drain a full platform keyboard queue, but yield if a producer keeps refilling it.
const MAX_EVENTS_PER_READ: u16 = 512;

/// This function is called by LVGL when it needs to read input data.
///
/// # Safety
///
/// This function may dereference a raw pointer.
pub(super) unsafe extern "C" fn binding_callback_function(
    input_device: *mut lvgl::lv_indev_t,
    data: *mut lvgl::lv_indev_data_t,
) {
    let user_data = unsafe { lvgl::lv_indev_get_user_data(input_device) as *mut UserData };

    let user_data = unsafe { &*user_data };
    let mut input_data: lvgl::lv_indev_data_t = match &user_data.source {
        InputSource::Physical(device) => {
            let mut data = InputData::default();
            device
                .read_sync(data.as_mut(), 0)
                .expect("Error reading from input device");
            #[cfg(feature = "pointer_wheel")]
            if user_data.kind == InputKind::Pointer && data.wheel_delta != 0 {
                // LVGL runs this callback under the graphics lock for this device.
                unsafe { super::wheel::scroll(input_device, &data) };
            }
            data.into()
        }
        #[cfg(feature = "input_injection")]
        InputSource::Virtual(queue) => queue
            .pop_for(user_data.kind)
            .or_else(|| {
                (user_data.kind == InputKind::Pointer).then(|| queue.current_pointer().into())
            })
            .unwrap_or_else(|| InputData::default().into()),
    };

    let events_read = user_data.events_read.get() + 1;
    input_data.continue_reading &= events_read < MAX_EVENTS_PER_READ;
    user_data.events_read.set(if input_data.continue_reading {
        events_read
    } else {
        0
    });

    unsafe {
        *data = input_data;
    }
}

pub(super) enum InputSource {
    Physical(&'static dyn DirectCharacterDevice),
    #[cfg(feature = "input_injection")]
    Virtual(Arc<InputQueue>),
}

pub(super) struct UserData {
    pub(super) source: InputSource,
    /// Counts callbacks in a single LVGL timer-mode read.
    /// LVGL ignores `continue_reading` in `LV_INDEV_MODE_EVENT`.
    pub(super) events_read: Cell<u16>,
    #[cfg(any(feature = "input_injection", feature = "pointer_wheel"))]
    pub(super) kind: InputKind,
}
