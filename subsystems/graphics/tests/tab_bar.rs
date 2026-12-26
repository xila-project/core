//! A tab bar is never larger than its tab view, and it shows the selected
//! title (xila-project/core#1618).
#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use core::{
    ffi::CStr,
    task::{Context, Poll},
};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{Manager, lvgl};
use shared::AnyByLayout;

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

const TITLES: [&CStr; 6] = [
    c"Chronometer",
    c"Temporizer",
    c"Calendar",
    c"Alarm clock",
    c"World clock",
    c"Settings",
];

/// Whether the title of tab `index` is completely inside the tab bar.
unsafe fn is_visible(tabs: *mut lvgl::lv_obj_t, index: i32) -> bool {
    unsafe {
        lvgl::lv_obj_update_layout(tabs);
        let mut bar = lvgl::lv_area_t::default();
        let mut button = lvgl::lv_area_t::default();
        lvgl::lv_obj_get_coords(lvgl::lv_tabview_get_tab_bar(tabs), &mut bar);
        lvgl::lv_obj_get_coords(lvgl::lv_tabview_get_tab_button(tabs, index), &mut button);
        button.x1 >= bar.x1 && button.x2 <= bar.x2 && button.y1 >= bar.y1 && button.y2 <= bar.y2
    }
}

#[test]
fn a_tab_bar_stays_in_its_tab_view_and_shows_the_selected_title() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager: &'static Manager = Box::leak(Box::new(task::block_on(
        graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false),
    )));
    let window = manager
        .with_lvgl_sync(|access| manager.create_window(access))
        .unwrap();

    manager
        .with_lvgl_sync(|_| {
            // SAFETY: the graphics lock is held, and the window keeps the
            // objects until each tab view is deleted.
            unsafe {
                // Titles that fit: the bar is as wide as its content.
                let tabs = lvgl::lv_tabview_create(window.as_object());
                lvgl::lv_tabview_add_tab(tabs, c"One".as_ptr());
                lvgl::lv_tabview_add_tab(tabs, c"Two".as_ptr());
                lvgl::lv_obj_update_layout(tabs);
                let bar = lvgl::lv_tabview_get_tab_bar(tabs);
                assert!(lvgl::lv_obj_get_width(bar) < lvgl::lv_obj_get_content_width(tabs) / 2);
                assert_eq!(lvgl::lv_obj_get_scroll_right(bar), 0);
                lvgl::lv_obj_delete(tabs);

                // Titles that do not fit, with the bar at the top and at a side.
                for side in [false, true] {
                    let tabs = lvgl::lv_tabview_create(window.as_object());
                    if side {
                        lvgl::lv_tabview_set_tab_bar_position(tabs, lvgl::lv_dir_t_LV_DIR_LEFT);
                    }
                    for title in TITLES.iter().chain(&TITLES) {
                        lvgl::lv_tabview_add_tab(tabs, title.as_ptr());
                    }
                    let last = 2 * TITLES.len() as i32 - 1;
                    let bar = lvgl::lv_tabview_get_tab_bar(tabs);
                    lvgl::lv_obj_update_layout(tabs);
                    assert!(lvgl::lv_obj_get_width(bar) <= lvgl::lv_obj_get_content_width(tabs));
                    assert!(lvgl::lv_obj_get_height(bar) <= lvgl::lv_obj_get_content_height(tabs));
                    assert_eq!(
                        lvgl::lv_obj_get_scrollbar_mode(bar),
                        lvgl::lv_scrollbar_mode_t_LV_SCROLLBAR_MODE_OFF
                    );
                    assert!(is_visible(tabs, 0));
                    assert!(!is_visible(tabs, last));

                    // A program selects a tab.
                    lvgl::lv_tabview_set_active(tabs, last as u32, false);
                    assert!(is_visible(tabs, last), "side bar: {side}");
                    lvgl::lv_tabview_set_active(tabs, 0, false);
                    assert!(is_visible(tabs, 0), "side bar: {side}");

                    // A swipe ends with a scroll of the content.
                    let content = lvgl::lv_tabview_get_content(tabs);
                    if side {
                        lvgl::lv_obj_scroll_to_y(content, lvgl::LV_COORD_MAX as i32, false);
                    } else {
                        lvgl::lv_obj_scroll_to_x(content, lvgl::LV_COORD_MAX as i32, false);
                    }
                    assert_eq!(lvgl::lv_tabview_get_tab_active(tabs), last as u32);
                    assert!(is_visible(tabs, last), "side bar: {side}");
                    lvgl::lv_obj_delete(tabs);
                }
            }
            Ok(())
        })
        .unwrap();
    drop(window);
}
