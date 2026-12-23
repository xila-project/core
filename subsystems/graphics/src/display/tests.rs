use super::*;
use core::task::{Context, Poll};
use file_system::{ControlCommandIdentifier, DirectBaseOperations, MountOperations, Size};
use portable_atomic::{AtomicI16, AtomicU8, AtomicU16};

const NO_ERROR: u8 = 0;
const RESIZE_CHECK_FAILS: u8 = 1;
const INVALID_FLAG: u8 = 2;
const RESOLUTION_FAILS: u8 = 3;

/// A square screen with a settable fault, size, density and resize report.
struct TestScreen {
    fault: AtomicU8,
    side: AtomicI16,
    resized: AtomicU8,
    /// Dots per inch, or zero for a driver without the command.
    density: AtomicU16,
}

impl TestScreen {
    const fn new(fault: u8) -> Self {
        Self {
            fault: AtomicU8::new(fault),
            side: AtomicI16::new(32),
            resized: AtomicU8::new(1),
            density: AtomicU16::new(0),
        }
    }
}

impl MountOperations for TestScreen {}
impl DirectCharacterDevice for TestScreen {}

impl DirectBaseOperations for TestScreen {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Ok(0))
    }

    fn write(&self, _: &mut Context<'_>, bytes: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Ok(bytes.len()))
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<io_error::Result<()>> {
        let fault = self.fault.load(Ordering::Relaxed);
        let side = self.side.load(Ordering::Relaxed);
        let density = self.density.load(Ordering::Relaxed);
        Poll::Ready(match command {
            GET_RESOLUTION::IDENTIFIER if fault == RESOLUTION_FAILS => {
                Err(io_error::Kind::InputOutput)
            }
            GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                .map(|resolution| *resolution = Point::new(side, side)),
            WAS_RESIZED::IDENTIFIER if fault == RESIZE_CHECK_FAILS => {
                Err(io_error::Kind::InputOutput)
            }
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| {
                *resized = if fault == INVALID_FLAG {
                    2
                } else {
                    self.resized.load(Ordering::Relaxed)
                }
            }),
            GET_DENSITY::IDENTIFIER if density > 0 => {
                GET_DENSITY::cast_output(output).map(|value| *value = density)
            }
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

/// Run the resize check and give the size of the display.
///
/// # Safety
///
/// Hold the graphics lock.
unsafe fn size_after_check(display: &Display) -> (i32, i32) {
    // SAFETY: the caller holds the lock and the display is live.
    unsafe {
        display.check_for_resizing();
        (
            lvgl::lv_display_get_horizontal_resolution(display.display),
            lvgl::lv_display_get_vertical_resolution(display.display),
        )
    }
}

#[test]
fn a_driver_fault_does_not_panic() {
    static SCREEN: TestScreen = TestScreen::new(RESOLUTION_FAILS);
    let _graphics = crate::manager::lock_for_test();
    // SAFETY: the test holds the graphics lock.
    unsafe { lvgl::lv_init() };
    // SAFETY: LVGL is initialized and the lock is held until the display drops.
    let failed = unsafe { Display::new(&SCREEN, 1024, false) };
    assert!(matches!(failed, Err(Error::DeviceFailure)));

    SCREEN.fault.store(NO_ERROR, Ordering::Relaxed);
    // SAFETY: as above.
    let display = unsafe { Display::new(&SCREEN, 1024, false) }.unwrap();
    for fault in [RESIZE_CHECK_FAILS, INVALID_FLAG, RESOLUTION_FAILS] {
        SCREEN.fault.store(fault, Ordering::Relaxed);
        // SAFETY: the lock is held.
        assert_eq!(unsafe { size_after_check(&display) }, (32, 32));
    }
}

#[test]
fn a_resize_report_changes_the_size_of_the_display() {
    static SCREEN: TestScreen = TestScreen::new(NO_ERROR);
    let _graphics = crate::manager::lock_for_test();
    // SAFETY: the test holds the graphics lock.
    unsafe { lvgl::lv_init() };
    // SAFETY: LVGL is initialized and the lock is held until the display drops.
    let display = unsafe { Display::new(&SCREEN, 1024, false) }.unwrap();

    SCREEN.side.store(48, Ordering::Relaxed);
    SCREEN.resized.store(0, Ordering::Relaxed);
    // SAFETY: the lock is held.
    assert_eq!(unsafe { size_after_check(&display) }, (32, 32));

    SCREEN.resized.store(1, Ordering::Relaxed);
    // SAFETY: the lock is held.
    assert_eq!(unsafe { size_after_check(&display) }, (48, 48));
}

#[test]
fn the_driver_sets_the_density_of_the_display() {
    static SCREEN: TestScreen = TestScreen::new(NO_ERROR);
    let _graphics = crate::manager::lock_for_test();
    // SAFETY: the test holds the graphics lock.
    unsafe { lvgl::lv_init() };
    let default = lvgl::LV_DPI_DEF as i32;
    // No command, the two limits, and the two nearest invalid values.
    for (density, expected) in [
        (0, default),
        (60, 60),
        (600, 600),
        (59, default),
        (601, default),
    ] {
        SCREEN.density.store(density, Ordering::Relaxed);
        // SAFETY: LVGL is initialized and the lock is held until the display
        // drops at the end of the iteration.
        let display = unsafe { Display::new(&SCREEN, 1024, false) }.unwrap();
        // SAFETY: the lock is held and the display is live.
        unsafe {
            assert_eq!(lvgl::lv_display_get_dpi(display.display), expected);
            // The only display is the default one.
            assert_eq!(crate::page::pixels(160), expected);
            assert_eq!(
                crate::page::size(),
                (32 * 160 / expected, 32 * 160 / expected)
            );
            assert!(!crate::page::is_wide());
        }
    }
}

#[test]
fn a_page_uses_the_density_of_its_display() {
    static SCREEN: TestScreen = TestScreen::new(NO_ERROR);
    let _graphics = crate::manager::lock_for_test();
    // SAFETY: the test holds the graphics lock.
    unsafe { lvgl::lv_init() };
    SCREEN.density.store(320, Ordering::Relaxed);
    for (side, wide) in [(1198, false), (1200, true)] {
        SCREEN.side.store(side, Ordering::Relaxed);
        // SAFETY: LVGL is initialized and the lock is held until the display
        // drops at the end of the iteration.
        let _display = unsafe { Display::new(&SCREEN, 1200, false) }.unwrap();
        // SAFETY: the lock is held. The object belongs to the screen of the
        // live display, which deletes it.
        unsafe {
            assert_eq!(crate::page::is_wide(), wide);
            let object = lvgl::lv_obj_create(lvgl::lv_screen_active());
            crate::page::set_up(object);
            let part = lvgl::lv_part_t_LV_PART_MAIN;
            assert_eq!(lvgl::lv_obj_get_style_pad_left(object, part), 24);
            assert_eq!(lvgl::lv_obj_get_style_pad_bottom(object, part), 24);
            assert_eq!(lvgl::lv_obj_get_style_pad_row(object, part), 16);
        }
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
