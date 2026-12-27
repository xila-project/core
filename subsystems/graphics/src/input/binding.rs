use core::cell::Cell;

#[cfg(feature = "screen_idle")]
use device::screen::Point;
use file_system::{DirectCharacterDevice, DirectSynchronousOperations};
#[cfg(feature = "input_injection")]
use portable_atomic_util::Arc;

use crate::lvgl;

use super::InputData;
#[cfg(any(
    feature = "input_injection",
    feature = "pointer_wheel",
    feature = "screen_idle"
))]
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
    #[cfg(feature = "pointer_wheel")]
    let mut wheel = None;
    // A physical device returns no bytes when it has no new sample.
    #[cfg(feature = "screen_idle")]
    let has_sample;
    let mut input_data: lvgl::lv_indev_data_t = match &user_data.source {
        InputSource::Physical(device) => {
            let mut data = InputData::default();
            let _length = device
                .read_sync(data.as_mut(), 0)
                .expect("Error reading from input device");
            #[cfg(feature = "screen_idle")]
            {
                has_sample = _length != 0;
            }
            #[cfg(feature = "pointer_wheel")]
            if user_data.kind == InputKind::Pointer && data.wheel_delta != 0 {
                wheel = Some(data);
            }
            data.into()
        }
        #[cfg(feature = "input_injection")]
        InputSource::Virtual(queue) => {
            #[cfg(feature = "screen_idle")]
            {
                has_sample = true;
            }
            queue
                .pop_for(user_data.kind)
                .or_else(|| {
                    (user_data.kind == InputKind::Pointer).then(|| queue.current_pointer().into())
                })
                .unwrap_or_else(|| InputData::default().into())
        }
    };

    #[cfg(feature = "screen_idle")]
    if crate::screen_idle::STATE.observes_input() || user_data.swallowing.get() {
        let pressed = input_data.state == lvgl::lv_indev_state_t_LV_INDEV_STATE_PRESSED;
        let pointer = user_data.kind == InputKind::Pointer;
        let sample = Point::new(input_data.point.x as i16, input_data.point.y as i16);
        // LVGL initializes the point to the last position given to this device.
        let previous = unsafe { (*data).point };
        let moved = pointer
            && has_sample
            && user_data
                .last_point
                .replace(Some(sample))
                .unwrap_or(Point::new(previous.x as i16, previous.y as i16))
                != sample;
        let active = pressed || moved;
        #[cfg(feature = "pointer_wheel")]
        let active = active || wheel.is_some();
        let withhold = if has_sample {
            crate::screen_idle::STATE.observe(
                if active {
                    crate::manager::tick_milliseconds()
                } else {
                    0
                },
                &user_data.swallowing,
                active,
                pressed,
            )
        } else {
            user_data.swallowing.get()
        };
        if pointer && (withhold || (!pressed && !moved)) {
            input_data.point = previous;
        }
        if withhold {
            input_data.state = lvgl::lv_indev_state_t_LV_INDEV_STATE_RELEASED;
            // Keep the last key when LVGL processes the synthetic release.
            input_data.key = unsafe { (*data).key };
            #[cfg(feature = "pointer_wheel")]
            {
                wheel = None;
            }
        }
    }

    #[cfg(feature = "pointer_wheel")]
    if let Some(wheel) = wheel {
        // LVGL runs this callback under the graphics lock for this device.
        unsafe { super::wheel::scroll(input_device, &wheel) };
    }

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
    #[cfg(any(
        feature = "input_injection",
        feature = "pointer_wheel",
        feature = "screen_idle"
    ))]
    pub(super) kind: InputKind,
    /// The pointer position of the previous read.
    #[cfg(feature = "screen_idle")]
    pub(super) last_point: Cell<Option<Point>>,
    /// This device withholds the gesture that woke the screen.
    #[cfg(feature = "screen_idle")]
    pub(super) swallowing: Cell<bool>,
}
