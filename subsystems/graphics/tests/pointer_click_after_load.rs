//! An injected pointer click reaches its widget, even when it is queued before
//! the first frame of a new window (xila-project/core#667).
//!
//! The report says that the first click after boot or login is sometimes
//! ignored. These tests find no loss in the graphics layer: the click waits
//! in the input queue until LVGL reads it, then its whole press reaches the
//! window.
#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use core::task::{Context, Poll};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{EventKind, Manager, lvgl};
use portable_atomic::{AtomicU32, Ordering};
use shared::AnyByLayout;
use std::cell::Cell;

static TEST_TICKS: AtomicU32 = AtomicU32::new(0);
extern "C" fn test_ticks() -> u32 {
    TEST_TICKS.load(Ordering::Relaxed)
}

struct Screen;
impl MountOperations for Screen {}
impl DirectCharacterDevice for Screen {}
impl DirectBaseOperations for Screen {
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
        Poll::Ready(match command {
            GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                .map(|resolution| *resolution = Point::new(320, 240)),
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

unsafe extern "C" fn count_click(event: *mut lvgl::lv_event_t) {
    let count = unsafe { &*lvgl::lv_event_get_user_data(event).cast::<Cell<u32>>() };
    count.set(count.get() + 1);
}

fn step(manager: &Manager, times: u32) {
    for _ in 0..times {
        TEST_TICKS.fetch_add(10, Ordering::Relaxed);
        manager
            .with_lvgl_sync(|access| {
                access.timer_handler();
                Ok(())
            })
            .unwrap();
    }
}

fn input_count(manager: &Manager) -> usize {
    manager
        .with_lvgl_sync(|_| {
            let mut input = core::ptr::null_mut();
            let mut count = 0;
            loop {
                // SAFETY: the graphics lock protects the list and its devices.
                input = unsafe { lvgl::lv_indev_get_next(input) };
                if input.is_null() {
                    return Ok(count);
                }
                count += 1;
            }
        })
        .unwrap()
}

/// Click a button that only the layout places, before any frame ran, with a
/// second pointer input that reports its idle state on every read, as the
/// platform's physical pointer does.
#[test]
fn a_click_queued_before_the_first_frame_reaches_the_window() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager: &'static Manager = Box::leak(Box::new(task::block_on(
        graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false),
    )));
    manager
        .with_lvgl_sync(|access| {
            access.set_tick_cb(test_ticks);
            Ok(())
        })
        .unwrap();
    task::block_on(manager.add_input_device(&Screen, graphics::input::InputKind::Pointer)).unwrap();

    assert_eq!(input_count(manager), 1);

    let clicks = Box::leak(Box::new(Cell::new(0_u32)));
    let mut window = manager
        .with_lvgl_sync(|access| manager.create_window(access))
        .unwrap();
    unsafe {
        let button = lvgl::lv_button_create(window.as_object());
        lvgl::lv_obj_set_size(button, 80, 40);
        lvgl::lv_obj_center(button);
        lvgl::lv_obj_add_event_cb(
            button,
            Some(count_click),
            lvgl::lv_event_code_t_LV_EVENT_CLICKED,
            core::ptr::from_ref(&*clicks).cast_mut().cast(),
        );
    }
    task::block_on(manager.inject_pointer_click(Point::new(160, 120))).unwrap();
    assert_eq!(input_count(manager), 3);
    // One pass in which every timer is due.
    step(manager, 10);
    assert_eq!(clicks.get(), 1);
    task::block_on(manager.inject_pointer_move(Point::new(160, 120))).unwrap();
    assert_eq!(input_count(manager), 3);

    let codes: Vec<_> = manager
        .with_lvgl_sync(|access| {
            Ok(core::iter::from_fn(|| window.pop_event(access))
                .map(|event| event.code)
                .filter(|code| !matches!(code, EventKind::StyleChanged | EventKind::SizeChanged))
                .collect())
        })
        .unwrap();
    assert_eq!(
        codes,
        [
            EventKind::Pressed,
            EventKind::Pressing,
            EventKind::Released,
            EventKind::ShortClicked,
            EventKind::SingleClicked,
            EventKind::Clicked
        ]
    );
    let dropped = manager
        .with_lvgl_sync(|access| Ok(window.dropped_event_count(access)))
        .unwrap();
    assert_eq!(dropped, 0);
    drop(window);
}
