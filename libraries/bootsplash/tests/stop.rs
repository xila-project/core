//! `Bootsplash::stop` deletes the logo while it holds the graphics lock. A
//! drop without `stop` leaves the logo to LVGL.
#![cfg(target_os = "linux")]
#![allow(clippy::disallowed_types, reason = "host-only test")]

testing_support::instantiate_global_allocator!();

use core::ffi::c_void;
use core::sync::atomic::{AtomicU8, Ordering};
use core::task::{Context, Poll};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{Manager, lvgl};
use shared::AnyByLayout;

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

#[test]
fn only_stop_deletes_the_logo_and_under_the_graphics_lock() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager: &'static Manager = Box::leak(Box::new(task::block_on(
        graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false),
    )));
    graphics::set_ffi_manager(manager);

    task::block_on(async {
        {
            let _dropped = bootsplash::Bootsplash::new(manager).await.unwrap();
            watch_logo(manager).await;
        }
        assert_eq!(DELETION.load(Ordering::SeqCst), NOT_DELETED);

        let bootsplash = bootsplash::Bootsplash::new(manager).await.unwrap();
        watch_logo(manager).await;

        bootsplash.stop(manager).await.unwrap();
    });

    assert_eq!(
        DELETION.load(Ordering::SeqCst),
        DELETED_WITH_LOCK,
        "the logo was not deleted, or was deleted without the graphics lock"
    );
}
