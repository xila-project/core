//! `Bootsplash::stop` waits for the end of the intro or of the ripple, draws
//! the final pose, then deletes the logo while it holds the graphics lock. A drop without `stop`
//! leaves the logo to LVGL.
#![cfg(target_os = "linux")]
#![allow(clippy::disallowed_types, reason = "host-only test")]

testing_support::instantiate_global_allocator!();

use core::ffi::c_void;
use core::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use core::task::{Context, Poll};
use core::time::Duration;
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use embassy_futures::select::select;
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{Manager, lvgl};
use shared::AnyByLayout;
use std::time::Instant;

/// A screen that accepts every frame.
struct Screen;
impl MountOperations for Screen {}
impl DirectCharacterDevice for Screen {}
impl DirectBaseOperations for Screen {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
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
        Poll::Ready(match command {
            GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                .map(|resolution| *resolution = Point::new(320, 240)),
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

const NOT_DELETED: u8 = 0;
const DELETED_WITH_LOCK: u8 = 1;
const DELETED_WITHOUT_LOCK: u8 = 2;

static DELETION: AtomicU8 = AtomicU8::new(NOT_DELETED);

/// Records whether the graphics lock was held when LVGL deleted the logo.
unsafe extern "C" fn on_delete(_event: *mut lvgl::lv_event_t) {
    UNDRAWN_AT_DELETION.store(UNDRAWN.load(Ordering::SeqCst), Ordering::SeqCst);
    let held = graphics::ffi_manager().try_lock().is_none();
    DELETION.store(
        if held {
            DELETED_WITH_LOCK
        } else {
            DELETED_WITHOUT_LOCK
        },
        Ordering::SeqCst,
    );
}

/// Number of changed areas that LVGL did not draw yet.
static UNDRAWN: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn on_change(_event: *mut lvgl::lv_event_t) {
    UNDRAWN.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn on_refresh(_event: *mut lvgl::lv_event_t) {
    UNDRAWN.store(0, Ordering::SeqCst);
}

/// Count the changes of the default display that are not drawn.
async fn watch_display(manager: &'static Manager) {
    let _guard = manager.lock().await;
    // SAFETY: the guard serializes the access to LVGL.
    unsafe {
        let display = lvgl::lv_display_get_default();
        lvgl::lv_display_add_event_cb(
            display,
            Some(on_change),
            lvgl::lv_event_code_t_LV_EVENT_INVALIDATE_AREA,
            core::ptr::null_mut(),
        );
        lvgl::lv_display_add_event_cb(
            display,
            Some(on_refresh),
            lvgl::lv_event_code_t_LV_EVENT_REFR_READY,
            core::ptr::null_mut(),
        );
    }
}

/// Changes that were not drawn when LVGL deleted the logo. The deletion itself
/// is one change.
static UNDRAWN_AT_DELETION: AtomicUsize = AtomicUsize::new(0);

/// Watch the deletion of the last object on the current screen.
async fn watch_logo(manager: &'static Manager) {
    let mut guard = manager.lock().await;
    let screen = guard
        .with_lvgl(|access| manager.get_current_screen(access))
        .unwrap()
        .unwrap();
    // SAFETY: the guard keeps the screen and logo live.
    unsafe {
        let logo = lvgl::lv_obj_get_child(screen, -1);
        assert!(!logo.is_null());
        lvgl::lv_obj_add_event_cb(
            logo,
            Some(on_delete),
            lvgl::lv_event_code_t_LV_EVENT_DELETE,
            core::ptr::null_mut::<c_void>(),
        );
    }
}

/// Durations of the two parts of the animation.
const INTRO: Duration = Duration::from_millis(900);
const RIPPLE: Duration = Duration::from_millis(2000);

/// Start the animation, call `stop` after `delay`, and return the time that the
/// logo was on screen.
async fn show_and_stop_after(manager: &'static Manager, delay: Duration) -> Duration {
    DELETION.store(NOT_DELETED, Ordering::SeqCst);
    let started = Instant::now();
    let bootsplash = bootsplash::Bootsplash::new(manager).await.unwrap();
    watch_logo(manager).await;

    task::Manager::sleep(delay).await;
    bootsplash.stop(manager).await.unwrap();

    assert_eq!(
        DELETION.load(Ordering::SeqCst),
        DELETED_WITH_LOCK,
        "the logo was not deleted, or was deleted without the graphics lock"
    );
    assert_eq!(
        UNDRAWN_AT_DELETION.load(Ordering::SeqCst),
        1,
        "the final pose was not drawn before the deletion"
    );
    started.elapsed()
}

#[task::test]
async fn only_stop_deletes_the_logo_after_its_movement_and_under_the_graphics_lock() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager: &'static Manager = Box::leak(Box::new(
        graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false).await,
    ));
    graphics::set_ffi_manager(manager);

    {
        let _dropped = bootsplash::Bootsplash::new(manager).await.unwrap();
        watch_logo(manager).await;
    }
    assert_eq!(DELETION.load(Ordering::SeqCst), NOT_DELETED);
    {
        // Remove the logo that stayed: its animation also changes the display.
        let mut guard = manager.lock().await;
        let screen = guard
            .with_lvgl(|access| manager.get_current_screen(access))
            .unwrap()
            .unwrap();
        // SAFETY: the guard keeps the screen live.
        unsafe { lvgl::lv_obj_clean(screen) };
    }
    watch_display(manager).await;

    let stops = async {
        // During the intro: the ripple does not start.
        let shown = show_and_stop_after(manager, Duration::from_millis(100)).await;
        assert!(shown >= INTRO, "the intro was cut after {shown:?}");
        assert!(shown < INTRO + RIPPLE, "a ripple started: {shown:?}");

        // During the ripple: it ends.
        let shown = show_and_stop_after(manager, INTRO + RIPPLE / 2).await;
        assert!(
            shown >= INTRO + RIPPLE,
            "the ripple was cut after {shown:?}"
        );
    };
    // A late graphics loop, as on a slow board: the last step of an animation
    // is a visible change, and `stop` sees the end before the next refresh. A
    // fixed time also prevents a sleep without an end (issue #1674).
    let sleep = |_| task::Manager::sleep(Duration::from_millis(100));
    select(manager.r#loop(sleep), stops).await;
}
