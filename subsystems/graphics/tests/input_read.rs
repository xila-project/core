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

/// A driver writes any bytes. Each value must stay valid.
#[test]
fn input_payload_accepts_every_byte_pattern() {
    fn plain<T: shared::PlainData>() {}
    plain::<InputData>();

    let mut data = InputData::default();
    data.as_mut().fill(0xff);
    assert_eq!(*data.get_touch(), State::Released);
    assert!(data.get_continue());
    assert_eq!(data.get_key(), Key::Character(0xff));

    for key in [
        Key::Character(0),
        Key::Character(b'\n'),
        Key::Enter,
        Key::End,
    ] {
        data.set_key(key);
        assert_eq!(data.get_key(), key);
    }
}

#[test]
fn wheel_payload_keeps_its_layout_and_leaves_lvgl_rotation_clear() {
    assert_eq!(size_of::<InputData>(), 10);
    for wheel_delta in [i16::MIN, -1, 0, 1, i16::MAX] {
        let data = InputData {
            wheel_delta,
            ..InputData::default()
        };
        let data: lvgl::lv_indev_data_t = data.into();
        assert_eq!(data.enc_diff, 0);
    }
}

unsafe fn create_list(screen: *mut lvgl::lv_obj_t) -> (*mut lvgl::lv_obj_t, *mut lvgl::lv_obj_t) {
    // SAFETY: the test holds the graphics lock and owns the screen.
    unsafe {
        let list = lvgl::lv_list_create(screen);
        lvgl::lv_obj_set_size(list, 96, 96);
        let first = lvgl::lv_list_add_button(list, ptr::null(), c"Item".as_ptr());
        for _ in 0..15 {
            lvgl::lv_list_add_button(list, ptr::null(), c"Item".as_ptr());
        }
        lvgl::lv_obj_update_layout(screen);
        (list, first)
    }
}

#[test]
fn pointer_wheel_scrolls_the_hovered_list_and_clamps_at_its_edges() {
    let _lvgl = testing_support::lock_lvgl();
    let _lvgl = LVGL.lock().unwrap_or_else(|error| error.into_inner());
    unsafe extern "C" fn record_wheel(event: *mut lvgl::lv_event_t) {
        let delta = unsafe { &*lvgl::lv_event_get_user_data(event).cast::<Cell<i32>>() };
        delta.set(unsafe { lvgl::lv_event_get_rotary_diff(event) });
    }

    let delta = Cell::new(0);
    let (reads, bottom, empty_hit_delta) = unsafe {
        lvgl::lv_init();
        let display = lvgl::lv_display_create(128, 128);
        let screen = lvgl::lv_display_get_screen_active(display);
        let (list, _) = create_list(screen);
        let bottom = lvgl::lv_obj_get_scroll_bottom(list);

        let input = Input::new(&WHEEL, InputKind::Pointer).unwrap();
        let indev = lvgl::lv_indev_get_next(ptr::null_mut());
        lvgl::lv_display_add_event_cb(
            display,
            Some(record_wheel),
            lvgl::lv_event_code_t_LV_EVENT_ROTARY,
            ptr::from_ref(&delta).cast_mut().cast(),
        );

        let reads = [
            Some(-1),
            None,
            Some(i16::MIN),
            Some(i16::MIN),
            Some(i16::MAX),
            Some(i16::MAX),
        ]
        .map(|step| {
            if let Some(wheel_delta) = step {
                WHEEL.0.lock().unwrap().push_back(InputData {
                    point: Point::new(20, 20),
                    wheel_delta,
                    ..InputData::default()
                });
            }
            lvgl::lv_indev_read(indev);
            (lvgl::lv_obj_get_scroll_y(list), delta.replace(0))
        });

        for root in [
            lvgl::lv_display_get_layer_sys(display),
            lvgl::lv_display_get_layer_top(display),
            screen,
            lvgl::lv_display_get_layer_bottom(display),
        ] {
            lvgl::lv_obj_remove_flag(root, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_CLICKABLE);
        }
        WHEEL.0.lock().unwrap().push_back(InputData {
            point: Point::new(120, 120),
            wheel_delta: -3,
            ..InputData::default()
        });
        lvgl::lv_indev_read(indev);
        let empty_hit_delta = delta.get();

        drop(input);
        lvgl::lv_display_delete(display);
        lvgl::lv_deinit();
        (reads, bottom, empty_hit_delta)
    };
    assert!(bottom > 42);
    if cfg!(feature = "pointer_wheel") {
        assert_eq!(
            reads,
            [
                (42, 0),
                (42, 0),
                (bottom, 0),
                (bottom, i32::from(i16::MIN)),
                (0, 0),
                (0, i32::from(i16::MAX)),
            ],
        );
        assert_eq!(empty_hit_delta, -3);
    } else {
        assert_eq!(reads, [(0, 0); 6]);
        assert_eq!(empty_hit_delta, 0);
    }
    assert!(WHEEL.0.lock().unwrap().is_empty());
}

#[test]
fn pointer_wheel_during_a_press_cancels_the_click_if_it_scrolls() {
    let _lvgl = testing_support::lock_lvgl();
    let _lvgl = LVGL.lock().unwrap_or_else(|error| error.into_inner());
    unsafe extern "C" fn count_click(event: *mut lvgl::lv_event_t) {
        let count = unsafe { &*lvgl::lv_event_get_user_data(event).cast::<Cell<u32>>() };
        count.set(count.get() + 1);
    }

    let clicks = Cell::new(0);
    let (at_limit, after_scroll) = unsafe {
        lvgl::lv_init();
        let display = lvgl::lv_display_create(128, 128);
        let screen = lvgl::lv_display_get_screen_active(display);
        let (list, first) = create_list(screen);
        lvgl::lv_obj_add_event_cb(
            first,
            Some(count_click),
            lvgl::lv_event_code_t_LV_EVENT_CLICKED,
            ptr::from_ref(&clicks).cast_mut().cast(),
        );

        let input = Input::new(&WHEEL, InputKind::Pointer).unwrap();
        let indev = lvgl::lv_indev_get_next(ptr::null_mut());
        let mut bounds = lvgl::lv_area_t::default();
        lvgl::lv_obj_get_coords(first, &mut bounds);
        let x = i16::try_from((bounds.x1 + bounds.x2) / 2).unwrap();
        let y = i16::try_from((bounds.y1 + bounds.y2) / 2).unwrap();
        let pointer = InputData {
            point: Point::new(x, y),
            ..InputData::default()
        };
        let results = [1, -1].map(|wheel_delta| {
            let mut pressed = pointer;
            pressed.set_state(State::Pressed);
            WHEEL.0.lock().unwrap().extend([
                pressed,
                InputData {
                    wheel_delta,
                    ..pressed
                },
                pointer,
            ]);
            lvgl::lv_indev_read(indev);
            (clicks.replace(0), lvgl::lv_obj_get_scroll_y(list))
        });

        drop(input);
        lvgl::lv_display_delete(display);
        lvgl::lv_deinit();
        (results[0], results[1])
    };
    assert_eq!(at_limit, (1, 0));
    if cfg!(feature = "pointer_wheel") {
        assert_eq!(after_scroll, (0, 42));
    } else {
        assert_eq!(after_scroll, (1, 0));
    }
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

#[test]
fn each_key_survives_the_byte_form_of_an_event() {
    let named = [
        Key::Up,
        Key::Down,
        Key::Right,
        Key::Left,
        Key::Escape,
        Key::Delete,
        Key::Backspace,
        Key::Enter,
        Key::Next,
        Key::Previous,
        Key::Home,
        Key::End,
    ];
    // A character with the code of a named key stays a character.
    let characters = (0..=u8::MAX).map(Key::Character);
    for key in named.into_iter().chain(characters) {
        let mut event = InputData::new(Point::new(3, 4), State::Pressed, key, true);
        let mut copy = InputData::default();
        copy.as_mut().copy_from_slice(event.as_mut());
        assert_eq!(copy, event);
        assert_eq!(copy.get_key(), key);

        copy.set_key(Key::Character(b'x'));
        copy.set_key(key);
        assert_eq!(copy, event);

        let read = lvgl::lv_indev_data_t::from(copy);
        assert_eq!(read.key, u32::from(key));
        assert!(read.continue_reading);
    }
}

#[test]
fn a_buffer_of_the_wrong_size_or_alignment_is_not_an_event() {
    #[repr(align(4))]
    struct Aligned([u8; size_of::<InputData>() + 1]);

    let mut buffer = Aligned([0xff; size_of::<InputData>() + 1]);
    assert!(<&mut InputData>::try_from(&mut buffer.0[..]).is_err());
    assert!(<&mut InputData>::try_from(&mut buffer.0[1..]).is_err());
    let event: &mut InputData = (&mut buffer.0[..size_of::<InputData>()])
        .try_into()
        .unwrap();
    // An unknown state is released.
    assert_eq!(*event.get_touch(), State::Released);
    assert!(event.get_continue());
}
