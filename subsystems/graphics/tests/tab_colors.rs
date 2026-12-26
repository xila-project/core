//! A tab keeps a readable title while the selection moves to it.
//!
//! A tab button that is not selected has no background color of its own. A
//! transition of the background color then starts from LVGL's default, which
//! is white, under the light title of the dark theme.
#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use core::task::{Context, Poll};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{Manager, lvgl, theme::RenderingMode};
use portable_atomic::{AtomicU32, Ordering};
use shared::AnyByLayout;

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

/// The background color and opacity that LVGL would draw now.
fn background(manager: &Manager, object: *mut lvgl::lv_obj_t) -> (u32, u8) {
    manager
        .with_lvgl_sync(|_| {
            // SAFETY: the graphics lock is held and the window keeps the object.
            unsafe {
                Ok((
                    lvgl::lv_color_to_u32(lvgl::lv_obj_get_style_bg_color(object, 0)) & 0xff_ffff,
                    lvgl::lv_obj_get_style_bg_opa(object, 0),
                ))
            }
        })
        .unwrap()
}

#[test]
fn a_newly_selected_tab_never_takes_a_color_that_is_not_its_own() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager: &'static Manager = Box::leak(Box::new(task::block_on(
        graphics::initialize_with_input_devices(time, &Screen, &[], 320 * 16 * 4, false),
    )));
    manager
        .with_lvgl_sync(|access| {
            access.set_tick_cb(test_ticks);
            Ok(())
        })
        .unwrap();
    let window = manager
        .with_lvgl_sync(|access| manager.create_window(access))
        .unwrap();

    for mode in [RenderingMode::Default, RenderingMode::Light] {
        task::block_on(manager.set_rendering_mode(mode)).unwrap();
        let (tabs, buttons) = manager
            .with_lvgl_sync(|_| {
                // SAFETY: the graphics lock is held and the window is live.
                unsafe {
                    let tabs = lvgl::lv_tabview_create(window.as_object());
                    lvgl::lv_tabview_add_tab(tabs, c"One".as_ptr());
                    lvgl::lv_tabview_add_tab(tabs, c"Two".as_ptr());
                    let bar = lvgl::lv_tabview_get_tab_bar(tabs);
                    Ok((tabs, [0, 1].map(|index| lvgl::lv_obj_get_child(bar, index))))
                }
            })
            .unwrap();
        // Transitions only start on objects that LVGL has drawn.
        step(manager, 30);
        let selected = background(manager, buttons[0]);

        for (button, previous) in [(buttons[1], buttons[0]), (buttons[0], buttons[1])] {
            manager
                .with_lvgl_sync(|_| {
                    // SAFETY: the graphics lock is held and the button is live.
                    unsafe {
                        lvgl::lv_obj_send_event(
                            button,
                            lvgl::lv_event_code_t_LV_EVENT_CLICKED,
                            core::ptr::null_mut(),
                        );
                    }
                    Ok(())
                })
                .unwrap();
            // At once, during the 150 ms of the theme's transition, and after.
            for steps in [0, 7, 30] {
                step(manager, steps);
                assert_eq!(
                    background(manager, button),
                    selected,
                    "{mode:?}, {steps} steps after the selection"
                );
                assert_eq!(background(manager, previous).1, 0);
            }
        }
        manager
            .with_lvgl_sync(|_| {
                // SAFETY: the graphics lock is held and nothing else keeps the tabs.
                unsafe { lvgl::lv_obj_delete(tabs) };
                Ok(())
            })
            .unwrap();
    }
    drop(window);
}
