use alloc::boxed::Box;
use file_system::{ControlCommand, DirectCharacterDevice};
use shared::AnyByLayout;

#[cfg(feature = "screen_idle")]
use core::cell::Cell;
use core::{ffi::c_void, ptr::null_mut, slice};
use portable_atomic::{AtomicBool, Ordering};
use task::power::{LockClass, SleepLock};

use crate::{Error, Result, color::RenderingColor, draw_buffer::Buffer};
use device::screen::{
    Area, GET_BRIGHTNESS, GET_RESOLUTION, Point, SET_BRIGHTNESS, SET_DRAWING_AREA, WAS_RESIZED,
};

use super::lvgl;

fn checked_buffer_size_bytes(pixel_count: usize, bytes_per_pixel: usize) -> Option<u32> {
    u32::try_from(pixel_count.checked_mul(bytes_per_pixel)?).ok()
}

struct UserData {
    device: &'static dyn DirectCharacterDevice,
}

pub struct Display {
    display: *mut lvgl::lv_display_t,
    user_data: core::ptr::NonNull<UserData>,
    _buffer_1: Buffer,
    _buffer_2: Option<Buffer>,
    #[cfg(not(feature = "screen_idle"))]
    _sleep_lock: SleepLock,
    // Screen idle transitions access this guard under the graphics lock.
    #[cfg(feature = "screen_idle")]
    sleep_lock: Cell<SleepLock>,
}

unsafe impl Send for Display {}

// SAFETY: Access to the sleep lock cell requires the graphics lock.
unsafe impl Sync for Display {}

#[cfg(feature = "screen_idle")]
impl crate::screen_idle::Backlight for Display {
    fn level(&self) -> Result<u8> {
        self.get_brightness()
    }

    fn set_level(&self, level: u8) -> Result<()> {
        self.set_brightness(level)
    }

    fn sleep_lock(&self) -> &Cell<SleepLock> {
        &self.sleep_lock
    }
}

unsafe extern "C" fn binding_callback_function(
    display: *mut lvgl::lv_disp_t,
    area: *const lvgl::lv_area_t,
    data: *mut u8,
) {
    let lv_area = unsafe { *area };
    let mut area = Area::new(
        Point::new(lv_area.x1 as i16, lv_area.y1 as i16),
        Point::new(lv_area.x2 as i16, lv_area.y2 as i16),
    );

    let buffer_size: usize =
        (area.get_width()) as usize * (area.get_height()) as usize * size_of::<RenderingColor>();

    let buffer = unsafe { slice::from_raw_parts(data as *const u8, buffer_size) };

    let user_data = unsafe { &*(lvgl::lv_display_get_user_data(display) as *const UserData) };

    let device = &user_data.device;

    // A failed flush drops the frame: LVGL must still learn that the flush is
    // over, or rendering stops, and a panic here would stop the whole system.
    let result = device
        .control_sync(
            SET_DRAWING_AREA::IDENTIFIER,
            AnyByLayout::from_mutable(&mut area),
            AnyByLayout::NONE,
        )
        .and_then(|()| device.write_sync(buffer, 0));
    if let Err(error) = result
        && !FLUSH_ERROR_REPORTED.swap(true, Ordering::Relaxed)
    {
        log::error!("Display flush failed, frames are dropped: {error}");
    }

    unsafe { lvgl::lv_display_flush_ready(display) };
}

fn brightness_error(error: io_error::Kind) -> Error {
    match error {
        io_error::Kind::Unsupported => Error::Unsupported,
        io_error::Kind::InvalidArgument => Error::InvalidParameter,
        _ => Error::DeviceFailure,
    }
}

/// Whether a flush error was logged: only the first one is, so that a failing
/// screen does not flood the log at the frame rate.
static FLUSH_ERROR_REPORTED: AtomicBool = AtomicBool::new(false);

/// Whether a failed resize check was logged: only the first failure is,
/// because the check runs at the frame rate.
static RESIZE_ERROR_REPORTED: AtomicBool = AtomicBool::new(false);

impl Drop for Display {
    fn drop(&mut self) {
        // SAFETY: construction requires this display to be dropped under the
        // graphics lock, before LVGL deinitializes.
        unsafe {
            lvgl::lv_display_delete(self.display);
            drop(Box::from_non_null(self.user_data));
        }
    }
}

impl Display {
    /// Create a display and attach its drawing buffers.
    ///
    /// # Safety
    ///
    /// LVGL must be initialized. Hold the graphics lock during creation and
    /// while dropping the display. Drop it before LVGL deinitializes.
    pub unsafe fn new(
        device: &'static dyn DirectCharacterDevice,
        buffer_size: usize,
        double_buffered: bool,
    ) -> Result<Self> {
        let buffer_size_bytes =
            checked_buffer_size_bytes(buffer_size, core::mem::size_of::<RenderingColor>())
                .ok_or(Error::OutOfMemory)?;

        // Get the resolution from the device.
        let mut resolution = Point::new(0, 0);
        device
            .control_sync(
                GET_RESOLUTION::IDENTIFIER,
                AnyByLayout::NONE,
                AnyByLayout::from_mutable(&mut resolution),
            )
            .map_err(|_| Error::DeviceFailure)?;

        // Create the display.
        // SAFETY: the caller holds the lock and LVGL is initialized.
        let lvgl_display: *mut lvgl_rust_sys::_lv_display_t = unsafe {
            lvgl::lv_display_create(resolution.get_x() as i32, resolution.get_y() as i32)
        };

        if lvgl_display.is_null() {
            return Err(Error::OutOfMemory);
        }

        // Set the buffer(s) and the render mode.
        let mut buffer_1 = Buffer::new(buffer_size);

        let mut buffer_2 = if double_buffered {
            Some(Buffer::new(buffer_size))
        } else {
            None
        };
        debug_assert_eq!(buffer_1.size_in_bytes(), buffer_size_bytes as usize);

        // SAFETY: the display is live under the graphics lock. The buffers
        // have the specified size and stay allocated until display deletion.
        unsafe {
            lvgl::lv_display_set_buffers(
                lvgl_display,
                buffer_1.as_mutable_pointer() as *mut c_void,
                buffer_2.as_mut().map_or(null_mut(), |buffer| {
                    buffer.as_mutable_pointer() as *mut c_void
                }),
                buffer_size_bytes,
                lvgl::lv_display_render_mode_t_LV_DISPLAY_RENDER_MODE_PARTIAL,
            )
        }

        // LVGL checks the buffers, for example their alignment, and returns
        // without registering them when a check fails: make sure it took
        // them, rather than return a display that cannot render.
        // SAFETY: the graphics lock protects the live display and its active buffer.
        let registered = unsafe {
            let active = lvgl::lv_display_get_buf_active(lvgl_display);
            !active.is_null() && (*active).data == buffer_1.as_mutable_pointer() as *mut u8
        };
        if !registered {
            // SAFETY: the new display is live and the caller still holds the lock.
            unsafe { lvgl::lv_display_delete(lvgl_display) };
            return Err(Error::FailedToRegister);
        }

        let user_data = core::ptr::NonNull::from(Box::leak(Box::new(UserData { device })));

        // SAFETY: the display owns this allocation until after deletion.
        unsafe { lvgl::lv_display_set_user_data(lvgl_display, user_data.as_ptr().cast()) };

        // SAFETY: the display is live under the lock. Its buffers and user
        // data stay allocated until after the last callback.
        unsafe { lvgl::lv_display_set_flush_cb(lvgl_display, Some(binding_callback_function)) }

        Ok(Self {
            display: lvgl_display,
            user_data,
            _buffer_1: buffer_1,
            _buffer_2: buffer_2,
            #[cfg(not(feature = "screen_idle"))]
            _sleep_lock: SleepLock::acquire(LockClass::Display),
            #[cfg(feature = "screen_idle")]
            sleep_lock: Cell::new(SleepLock::acquire(LockClass::Display)),
        })
    }

    /// Resize the LVGL display when the screen device reports a change.
    ///
    /// A driver fault must not stop the whole system: the display keeps its
    /// size, and the first fault is logged.
    ///
    /// # Safety
    ///
    /// Hold the graphics lock.
    pub(crate) unsafe fn check_for_resizing(&self) {
        let resolution = match self.new_resolution() {
            Ok(Some(resolution)) => resolution,
            Ok(None) => return,
            Err(error) => {
                if !RESIZE_ERROR_REPORTED.swap(true, Ordering::Relaxed) {
                    log::error!("Display resize check failed, the size stays: {error}");
                }
                return;
            }
        };

        // SAFETY: the caller holds the lock and this display is live.
        unsafe {
            lvgl::lv_display_set_resolution(
                self.display,
                resolution.get_x() as i32,
                resolution.get_y() as i32,
            );
        }
    }

    /// The resolution of the screen, when the driver reports a change.
    fn new_resolution(&self) -> io_error::Result<Option<Point>> {
        let mut was_resized = 0u8;
        self.device().control_sync(
            WAS_RESIZED::IDENTIFIER,
            AnyByLayout::NONE,
            AnyByLayout::from_mutable(&mut was_resized),
        )?;

        // The payload is a flag byte written by the driver.
        if !bool::try_from(was_resized).map_err(|_| io_error::Kind::InvalidData)? {
            return Ok(None);
        }

        let mut resolution = Point::new(0, 0);
        self.device().control_sync(
            GET_RESOLUTION::IDENTIFIER,
            AnyByLayout::NONE,
            AnyByLayout::from_mutable(&mut resolution),
        )?;
        Ok(Some(resolution))
    }

    fn device(&self) -> &'static dyn DirectCharacterDevice {
        // SAFETY: the display owns this allocation and the device never changes.
        unsafe { self.user_data.as_ref().device }
    }

    /// Read the screen's backlight brightness, from
    /// [`BRIGHTNESS_OFF`](device::screen::BRIGHTNESS_OFF) to
    /// [`BRIGHTNESS_FULL`](device::screen::BRIGHTNESS_FULL).
    ///
    /// Returns [`Error::Unsupported`] when the screen has no brightness
    /// control. This only talks to the screen device, not to LVGL, so it does
    /// not need the LVGL lock.
    pub fn get_brightness(&self) -> Result<u8> {
        let mut level = 0u8;
        self.device()
            .control_sync(
                GET_BRIGHTNESS::IDENTIFIER,
                AnyByLayout::NONE,
                AnyByLayout::from_mutable(&mut level),
            )
            .map_err(brightness_error)?;
        Ok(level)
    }

    /// Set the screen's backlight brightness; see [`Display::get_brightness`].
    pub fn set_brightness(&self, level: u8) -> Result<()> {
        let mut level = level;
        self.device()
            .control_sync(
                SET_BRIGHTNESS::IDENTIFIER,
                AnyByLayout::from_mutable(&mut level),
                AnyByLayout::NONE,
            )
            .map_err(brightness_error)
    }

    pub fn get_lvgl_display(&self) -> *mut lvgl::lv_display_t {
        self.display
    }

    /// Get the active screen.
    ///
    /// # Safety
    ///
    /// Hold the graphics lock.
    pub unsafe fn get_object(&self) -> *mut lvgl::lv_obj_t {
        // SAFETY: the caller holds the lock and this display is live.
        unsafe { lvgl::lv_display_get_screen_active(self.display) }
    }

    /// Get the current display resolution.
    ///
    /// # Safety
    ///
    /// Hold the graphics lock.
    pub unsafe fn get_resolution(&self) -> Point {
        // SAFETY: the caller holds the lock and this display is live.
        unsafe {
            Point::new(
                lvgl::lv_display_get_horizontal_resolution(self.display) as i16,
                lvgl::lv_display_get_vertical_resolution(self.display) as i16,
            )
        }
    }

    /// The caller holds the graphics lock.
    #[cfg(feature = "user_interface_inspection")]
    pub(crate) unsafe fn capture_scene(&self) -> Result<crate::screenshot::Scene> {
        // SAFETY: the display keeps these objects live under the graphics lock.
        unsafe {
            crate::screenshot::Scene::new(
                self.get_resolution(),
                self.get_object(),
                lvgl::lv_display_get_layer_top(self.display),
                lvgl::lv_display_get_layer_sys(self.display),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::task::{Context, Poll};
    use file_system::{ControlCommandIdentifier, DirectBaseOperations, MountOperations, Size};
    use portable_atomic::AtomicU8;

    const NO_ERROR: u8 = 0;
    const RESIZE_CHECK_FAILS: u8 = 1;
    const INVALID_FLAG: u8 = 2;
    const RESOLUTION_FAILS: u8 = 3;

    struct FaultyScreen(AtomicU8);
    impl MountOperations for FaultyScreen {}
    impl DirectCharacterDevice for FaultyScreen {}
    impl DirectBaseOperations for FaultyScreen {
        fn read(
            &self,
            _: &mut Context<'_>,
            _: &mut [u8],
            _: Size,
        ) -> Poll<io_error::Result<usize>> {
            Poll::Ready(Ok(0))
        }
        fn write(
            &self,
            _: &mut Context<'_>,
            bytes: &[u8],
            _: Size,
        ) -> Poll<io_error::Result<usize>> {
            Poll::Ready(Ok(bytes.len()))
        }
        fn control(
            &self,
            _: &mut Context<'_>,
            command: ControlCommandIdentifier,
            _: &AnyByLayout,
            output: &mut AnyByLayout,
        ) -> Poll<io_error::Result<()>> {
            let fault = self.0.load(Ordering::Relaxed);
            Poll::Ready(match command {
                GET_RESOLUTION::IDENTIFIER if fault == RESOLUTION_FAILS => {
                    Err(io_error::Kind::InputOutput)
                }
                GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                    .map(|resolution| *resolution = Point::new(32, 32)),
                WAS_RESIZED::IDENTIFIER if fault == RESIZE_CHECK_FAILS => {
                    Err(io_error::Kind::InputOutput)
                }
                WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output)
                    .map(|resized| *resized = if fault == INVALID_FLAG { 2 } else { 1 }),
                _ => Err(io_error::Kind::Unsupported),
            })
        }
    }

    #[test]
    fn a_driver_fault_does_not_panic() {
        static SCREEN: FaultyScreen = FaultyScreen(AtomicU8::new(RESOLUTION_FAILS));
        let _graphics = crate::manager::lock_for_test();
        // SAFETY: the test holds the graphics lock.
        unsafe { lvgl::lv_init() };
        // SAFETY: LVGL is initialized and the lock is held until the display drops.
        let failed = unsafe { Display::new(&SCREEN, 1024, false) };
        assert!(matches!(failed, Err(Error::DeviceFailure)));

        SCREEN.0.store(NO_ERROR, Ordering::Relaxed);
        // SAFETY: as above.
        let display = unsafe { Display::new(&SCREEN, 1024, false) }.unwrap();
        for fault in [RESIZE_CHECK_FAILS, INVALID_FLAG, RESOLUTION_FAILS] {
            SCREEN.0.store(fault, Ordering::Relaxed);
            // SAFETY: the lock is held.
            unsafe { display.check_for_resizing() };
            // SAFETY: the lock is held and the display is live.
            let width = unsafe { lvgl::lv_display_get_horizontal_resolution(display.display) };
            assert_eq!(width, 32);
        }
    }

    #[test]
    fn lvgl_buffer_size_is_in_bytes_for_supported_color_depths() {
        assert_eq!(checked_buffer_size_bytes(800, 2), Some(1600));
        assert_eq!(checked_buffer_size_bytes(800, 4), Some(3200));
    }

    #[test]
    fn lvgl_buffer_size_rejects_overflow() {
        assert_eq!(checked_buffer_size_bytes(usize::MAX, 4), None);
        assert_eq!(checked_buffer_size_bytes(u32::MAX as usize, 2), None);
    }
}
