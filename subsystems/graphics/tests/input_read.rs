#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use device::screen::Point;
use file_system::{DirectBaseOperations, DirectCharacterDevice, MountOperations, Size};
use graphics::{
    input::{Input, InputData, InputKind, Key, State},
    lvgl,
};
use std::{
    cell::Cell,
    collections::VecDeque,
    ffi::CStr,
    ptr,
    sync::Mutex,
    task::{Context, Poll},
};

struct QueuedInput(Mutex<VecDeque<InputData>>);

impl DirectBaseOperations for QueuedInput {
    fn read(
        &self,
        _: &mut Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        let mut events = self.0.lock().unwrap();
        let Some(event) = events.pop_front() else {
            return Poll::Ready(Ok(0));
        };
        let data: &mut InputData = buffer.try_into().unwrap();
        *data = event;
        data.set_continue(!events.is_empty());
        Poll::Ready(Ok(buffer.len()))
    }

    fn write(&self, _: &mut Context<'_>, _: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }
}

impl MountOperations for QueuedInput {}
impl DirectCharacterDevice for QueuedInput {}

/// LVGL owns global state, so these tests must initialize and use it serially.
static LVGL: Mutex<()> = Mutex::new(());

static KEYPAD: QueuedInput = QueuedInput(Mutex::new(VecDeque::new()));
static POINTER: QueuedInput = QueuedInput(Mutex::new(VecDeque::new()));
static WHEEL: QueuedInput = QueuedInput(Mutex::new(VecDeque::new()));
static BACKLOG: QueuedInput = QueuedInput(Mutex::new(VecDeque::new()));

#[test]
fn keypad_delivers_the_whole_queue_in_one_read() {
    let _lvgl = testing_support::lock_lvgl();
    let events = b"aab".iter().copied().flat_map(|byte| {
        [State::Pressed, State::Released]
            .map(|state| InputData::new(Point::default(), state, Key::Character(byte), false))
    });
    KEYPAD.0.lock().unwrap().extend(events);

    let _lvgl = LVGL.lock().unwrap_or_else(|error| error.into_inner());
    let text = unsafe {
        lvgl::lv_init();
        let display = lvgl::lv_display_create(128, 128);
        let screen = lvgl::lv_display_get_screen_active(display);
        let textarea = lvgl::lv_textarea_create(screen);
        let group = lvgl::lv_group_create();
        lvgl::lv_group_add_obj(group, textarea);
        lvgl::lv_group_set_default(group);

        let input = Input::new(&KEYPAD, InputKind::Keypad).unwrap();
        lvgl::lv_indev_read(lvgl::lv_indev_get_next(ptr::null_mut()));
        let text = CStr::from_ptr(lvgl::lv_textarea_get_text(textarea))
            .to_str()
            .unwrap()
            .to_owned();

        drop(input);
        lvgl::lv_group_delete(group);
        lvgl::lv_display_delete(display);
        lvgl::lv_deinit();
        text
    };
    assert_eq!(text, "aab");
    assert!(KEYPAD.0.lock().unwrap().is_empty());
}

#[test]
fn pointer_press_and_release_in_one_read_register_a_click() {
    let _lvgl = testing_support::lock_lvgl();
    unsafe extern "C" fn count_click(event: *mut lvgl::lv_event_t) {
        let count = unsafe { &*lvgl::lv_event_get_user_data(event).cast::<Cell<u32>>() };
        count.set(count.get() + 1);
    }

    let events = [State::Pressed, State::Released]
        .map(|state| InputData::new(Point::new(20, 20), state, Key::Character(0), false));
    POINTER.0.lock().unwrap().extend(events);

    let _lvgl = LVGL.lock().unwrap_or_else(|error| error.into_inner());
    let clicks = Cell::new(0_u32);
    unsafe {
        lvgl::lv_init();
        let display = lvgl::lv_display_create(128, 128);
        let screen = lvgl::lv_display_get_screen_active(display);
        let button = lvgl::lv_button_create(screen);
        lvgl::lv_obj_set_pos(button, 10, 10);
        lvgl::lv_obj_set_size(button, 40, 40);
        lvgl::lv_obj_add_event_cb(
            button,
            Some(count_click),
            lvgl::lv_event_code_t_LV_EVENT_CLICKED,
            ptr::from_ref(&clicks).cast_mut().cast(),
        );
        lvgl::lv_obj_update_layout(screen);

        let input = Input::new(&POINTER, InputKind::Pointer).unwrap();
        lvgl::lv_indev_read(lvgl::lv_indev_get_next(ptr::null_mut()));

        drop(input);
        lvgl::lv_display_delete(display);
        lvgl::lv_deinit();
    }
    assert_eq!(clicks.get(), 1);
    assert!(POINTER.0.lock().unwrap().is_empty());
}

#[test]
fn wheel_delta_converts_to_lvgl_steps() {
    assert_eq!(size_of::<InputData>(), 10);
    for wheel_delta in [i16::MIN, -1, 0, 1, i16::MAX] {
        let data = InputData {
            wheel_delta,
            ..InputData::default()
        };
        let data: lvgl::lv_indev_data_t = data.into();
        assert_eq!(data.enc_diff, wheel_delta);
    }
}

#[test]
fn pointer_wheel_scrolls_once_per_event() {
    let _lvgl = testing_support::lock_lvgl();
    let _lvgl = LVGL.lock().unwrap_or_else(|error| error.into_inner());
    let (start, down, idle, up) = unsafe {
        lvgl::lv_init();
        let display = lvgl::lv_display_create(128, 128);
        let screen = lvgl::lv_display_get_screen_active(display);
        let scrollable = lvgl::lv_obj_create(screen);
        lvgl::lv_obj_set_size(scrollable, 100, 100);
        // Use enough scroll distance for LVGL's momentum decay to move the object.
        lvgl::lv_obj_set_style_rotary_sensitivity(scrollable, 8 * 256, 0);
        let content = lvgl::lv_obj_create(scrollable);
        lvgl::lv_obj_set_size(content, 50, 200);
        lvgl::lv_obj_remove_flag(content, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_CLICKABLE);
        lvgl::lv_obj_update_layout(screen);

        let input = Input::new(&WHEEL, InputKind::Pointer).unwrap();
        let indev = lvgl::lv_indev_get_next(ptr::null_mut());
        let released = InputData::new(
            Point::new(20, 20),
            State::Released,
            Key::Character(0),
            false,
        );
        // LVGL sends wheel steps to the last pressed object.
        WHEEL.0.lock().unwrap().extend([
            InputData {
                state: State::Pressed,
                ..released
            },
            released,
        ]);
        lvgl::lv_indev_read(indev);
        let start = lvgl::lv_obj_get_scroll_y(scrollable);

        WHEEL.0.lock().unwrap().push_back(InputData {
            wheel_delta: -1,
            ..released
        });
        lvgl::lv_indev_read(indev);
        for _ in 0..8 {
            lvgl::lv_tick_inc(20);
            lvgl::lv_anim_refr_now();
        }
        let down = lvgl::lv_obj_get_scroll_y(scrollable);

        lvgl::lv_indev_read(indev);
        lvgl::lv_tick_inc(20);
        lvgl::lv_anim_refr_now();
        let idle = lvgl::lv_obj_get_scroll_y(scrollable);

        WHEEL.0.lock().unwrap().push_back(InputData {
            wheel_delta: 1,
            ..released
        });
        lvgl::lv_indev_read(indev);
        lvgl::lv_tick_inc(20);
        lvgl::lv_anim_refr_now();
        let up = lvgl::lv_obj_get_scroll_y(scrollable);

        drop(input);
        lvgl::lv_display_delete(display);
        lvgl::lv_deinit();
        (start, down, idle, up)
    };
    assert!(down > start);
    assert_eq!(idle, down);
    assert!(up < down);
    assert!(WHEEL.0.lock().unwrap().is_empty());
}

#[test]
fn a_short_drain_leaves_the_next_read_its_full_budget() {
    let _lvgl = testing_support::lock_lvgl();
    let _lvgl = LVGL.lock().unwrap_or_else(|error| error.into_inner());
    let (after_short, after_first, after_second) = unsafe {
        lvgl::lv_init();
        let display = lvgl::lv_display_create(128, 128);
        let input = Input::new(&BACKLOG, InputKind::Pointer).unwrap();
        let indev = lvgl::lv_indev_get_next(ptr::null_mut());

        BACKLOG.0.lock().unwrap().resize(3, InputData::default());
        lvgl::lv_indev_read(indev);
        let after_short = BACKLOG.0.lock().unwrap().len();

        BACKLOG.0.lock().unwrap().resize(514, InputData::default());
        lvgl::lv_indev_read(indev);
        let after_first = BACKLOG.0.lock().unwrap().len();
        lvgl::lv_indev_read(indev);
        let after_second = BACKLOG.0.lock().unwrap().len();

        drop(input);
        lvgl::lv_display_delete(display);
        lvgl::lv_deinit();
        (after_short, after_first, after_second)
    };
    assert_eq!((after_short, after_first, after_second), (0, 2, 0));
}
