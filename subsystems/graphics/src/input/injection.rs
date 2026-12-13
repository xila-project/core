use alloc::collections::VecDeque;
use core::cell::{Cell, RefCell};

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
use portable_atomic_util::Arc;

use crate::{Error, Result, lvgl};
use device::screen::Point;

use super::{InputData, InputKind, Key, State};

pub(crate) const INPUT_EVENT_QUEUE_CAPACITY: usize = 512;

#[derive(Clone, Copy)]
enum InjectedEvent {
    Pointer { point: Point, state: State },
    Key { key: [u8; 4], state: State },
}

impl InjectedEvent {
    fn kind(&self) -> InputKind {
        match self {
            Self::Pointer { .. } => InputKind::Pointer,
            Self::Key { .. } => InputKind::Keypad,
        }
    }
}

pub(crate) struct InputQueue {
    events: Mutex<CriticalSectionRawMutex, RefCell<VecDeque<InjectedEvent>>>,
    /// Latest queued pointer state, which new pointer events build on.
    pointer: Mutex<CriticalSectionRawMutex, Cell<(Point, State)>>,
    /// Latest pointer state handed to LVGL, reported while other events are ahead.
    delivered_pointer: Mutex<CriticalSectionRawMutex, Cell<(Point, State)>>,
}

impl InputQueue {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            events: Mutex::new(RefCell::new(VecDeque::new())),
            pointer: Mutex::new(Cell::new((Point::default(), State::Released))),
            delivered_pointer: Mutex::new(Cell::new((Point::default(), State::Released))),
        })
    }

    fn reserve_storage(events: &mut VecDeque<InjectedEvent>) -> Result<()> {
        if events.capacity() == 0 {
            events
                .try_reserve_exact(INPUT_EVENT_QUEUE_CAPACITY)
                .map_err(|_| Error::OutOfMemory)?;
        }
        Ok(())
    }

    fn enqueue(&self, event: InjectedEvent) -> Result<()> {
        self.events.lock(|events| {
            let mut events = events.borrow_mut();
            if events.len() >= INPUT_EVENT_QUEUE_CAPACITY {
                return Err(Error::AlreadyInUse);
            }
            Self::reserve_storage(&mut events)?;
            events.push_back(event);
            Ok(())
        })
    }

    pub(crate) fn pointer_move(&self, point: Point) -> Result<()> {
        self.events.lock(|events| {
            let mut events = events.borrow_mut();
            if events.len() >= INPUT_EVENT_QUEUE_CAPACITY {
                return Err(Error::AlreadyInUse);
            }
            Self::reserve_storage(&mut events)?;
            let state = self.pointer.lock(|last| {
                let (_, state) = last.get();
                last.set((point, state));
                state
            });
            events.push_back(InjectedEvent::Pointer { point, state });
            Ok(())
        })
    }

    pub(crate) fn pointer_button(&self, state: State) -> Result<()> {
        self.events.lock(|events| {
            let mut events = events.borrow_mut();
            if events.len() >= INPUT_EVENT_QUEUE_CAPACITY {
                return Err(Error::AlreadyInUse);
            }
            Self::reserve_storage(&mut events)?;
            let (point, _) = self.pointer.lock(|last| {
                let (point, _) = last.get();
                last.set((point, state));
                (point, state)
            });
            events.push_back(InjectedEvent::Pointer { point, state });
            Ok(())
        })
    }

    /// Queue a whole pointer click, or leave the queue unchanged.
    pub(crate) fn pointer_click(&self, point: Point) -> Result<()> {
        self.events.lock(|events| {
            let mut events = events.borrow_mut();
            if events.len() > INPUT_EVENT_QUEUE_CAPACITY - 3 {
                return Err(Error::AlreadyInUse);
            }
            self.pointer.lock(|pointer| {
                if pointer.get().1 != State::Released {
                    return Err(Error::AlreadyInUse);
                }
                Self::reserve_storage(&mut events)?;
                for state in [State::Released, State::Pressed, State::Released] {
                    events.push_back(InjectedEvent::Pointer { point, state });
                }
                pointer.set((point, State::Released));
                Ok(())
            })
        })
    }

    /// Enqueue as many whole printable Unicode characters as fit, returning bytes accepted.
    pub(crate) fn text_chunk(&self, text: &str) -> Result<usize> {
        if text.is_empty() {
            return Ok(0);
        }
        if text.chars().any(char::is_control) {
            return Err(Error::InvalidParameter);
        }
        self.events.lock(|events| {
            let mut events = events.borrow_mut();
            let capacity = (INPUT_EVENT_QUEUE_CAPACITY - events.len()) / 2;
            if capacity == 0 {
                return Err(Error::AlreadyInUse);
            }
            Self::reserve_storage(&mut events)?;
            let mut bytes = 0;
            for character in text.chars().take(capacity) {
                let mut encoded = [0; 4];
                let length = character.encode_utf8(&mut encoded).len();
                // LVGL treats text keys as native-endian packed UTF-8, while
                // ASCII keys remain their numeric byte value.
                let key = if length == 1 {
                    u32::from(encoded[0])
                } else {
                    u32::from_ne_bytes(encoded)
                };
                for state in [State::Pressed, State::Released] {
                    events.push_back(InjectedEvent::Key {
                        key: key.to_ne_bytes(),
                        state,
                    });
                }
                bytes += length;
            }
            Ok(bytes)
        })
    }

    pub(crate) fn key_press(&self, key: Key) -> Result<()> {
        self.events.lock(|events| {
            let mut events = events.borrow_mut();
            if events.len() > INPUT_EVENT_QUEUE_CAPACITY - 2 {
                return Err(Error::AlreadyInUse);
            }
            Self::reserve_storage(&mut events)?;
            for state in [State::Pressed, State::Released] {
                events.push_back(InjectedEvent::Key {
                    key: u32::from(key).to_ne_bytes(),
                    state,
                });
            }
            Ok(())
        })
    }

    pub(crate) fn key(&self, key: Key, state: State) -> Result<()> {
        self.enqueue(InjectedEvent::Key {
            key: u32::from(key).to_ne_bytes(),
            state,
        })
    }

    pub(crate) fn text(&self, text: &str) -> Result<usize> {
        if text.is_empty() {
            return Ok(0);
        }
        if !text.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
            return Err(Error::InvalidParameter);
        }
        let event_count = text.len().checked_mul(2).ok_or(Error::InvalidParameter)?;
        self.events.lock(|events| {
            let mut events = events.borrow_mut();
            if events.len().saturating_add(event_count) > INPUT_EVENT_QUEUE_CAPACITY {
                return Err(Error::AlreadyInUse);
            }
            Self::reserve_storage(&mut events)?;
            for byte in text.bytes() {
                let key = Key::Character(byte);
                events.push_back(InjectedEvent::Key {
                    key: u32::from(key).to_ne_bytes(),
                    state: State::Pressed,
                });
                events.push_back(InjectedEvent::Key {
                    key: u32::from(key).to_ne_bytes(),
                    state: State::Released,
                });
            }
            Ok(text.len())
        })
    }

    pub(crate) fn pop_for(&self, kind: InputKind) -> Option<lvgl::lv_indev_data_t> {
        self.events.lock(|events| {
            let mut events = events.borrow_mut();
            if events.front()?.kind() != kind {
                return None;
            }
            let event = events.pop_front()?;
            let continue_reading = events.front().is_some_and(|next| next.kind() == kind);
            match event {
                InjectedEvent::Pointer { point, state } => {
                    self.delivered_pointer
                        .lock(|delivered| delivered.set((point, state)));
                    Some(InputData::new(point, state, Key::Character(0), continue_reading).into())
                }
                InjectedEvent::Key { key, state } => Some(lvgl::lv_indev_data_t {
                    key: u32::from_ne_bytes(key),
                    state: state.into(),
                    continue_reading,
                    ..Default::default()
                }),
            }
        })
    }

    /// The last pointer state delivered to LVGL.
    ///
    /// Pointer events still queued behind other events are not reported yet, so a
    /// queued press cannot overtake the keys injected before it.
    pub(crate) fn current_pointer(&self) -> InputData {
        self.delivered_pointer.lock(|pointer| {
            let (point, state) = pointer.get();
            InputData::new(point, state, Key::Character(0), false)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_event_reserves_storage_and_later_events_reuse_it() {
        let queue = InputQueue::new();
        let capacity = || queue.events.lock(|events| events.borrow().capacity());
        assert!(queue.pop_for(InputKind::Pointer).is_none());
        assert!(queue.pop_for(InputKind::Keypad).is_none());
        assert_eq!(queue.text(""), Ok(0));
        assert_eq!(queue.text_chunk(""), Ok(0));
        assert_eq!(queue.text("é"), Err(Error::InvalidParameter));
        assert_eq!(capacity(), 0);

        queue.key(Key::Enter, State::Pressed).unwrap();
        assert!(capacity() >= INPUT_EVENT_QUEUE_CAPACITY);
        let reserved = capacity();
        let press = queue.pop_for(InputKind::Keypad).unwrap();
        assert_eq!(press.state, State::Pressed.into());
        queue.key(Key::Enter, State::Released).unwrap();
        let release = queue.pop_for(InputKind::Keypad).unwrap();
        assert_eq!(release.state, State::Released.into());
        assert_eq!(capacity(), reserved);
    }

    #[test]
    fn click_is_atomic_at_capacity_and_preserves_order() {
        let queue = InputQueue::new();
        for _ in 0..INPUT_EVENT_QUEUE_CAPACITY - 2 {
            queue.key(Key::Enter, State::Released).unwrap();
        }
        let point = Point::new(12, 17);
        assert_eq!(queue.pointer_click(point), Err(Error::AlreadyInUse));
        assert_eq!(queue.current_pointer().get_point(), &Point::default());
        for _ in 0..INPUT_EVENT_QUEUE_CAPACITY - 2 {
            queue.pop_for(InputKind::Keypad).unwrap();
        }
        queue.pointer_click(point).unwrap();
        for state in [State::Released, State::Pressed, State::Released] {
            let event = queue.pop_for(InputKind::Pointer).unwrap();
            assert_eq!(event.point.x, 12);
            assert_eq!(event.point.y, 17);
            assert_eq!(event.state, state.into());
        }
    }

    #[test]
    fn unicode_text_queues_whole_characters_with_backpressure() {
        let queue = InputQueue::new();
        for _ in 0..INPUT_EVENT_QUEUE_CAPACITY - 2 {
            queue.key(Key::Enter, State::Released).unwrap();
        }
        assert_eq!(queue.text_chunk("é中"), Ok(2));
        assert_eq!(queue.text_chunk("中"), Err(Error::AlreadyInUse));
        for _ in 0..INPUT_EVENT_QUEUE_CAPACITY - 2 {
            queue.pop_for(InputKind::Keypad).unwrap();
        }
        let press = queue.pop_for(InputKind::Keypad).unwrap();
        let release = queue.pop_for(InputKind::Keypad).unwrap();
        assert_eq!(press.key, u32::from_ne_bytes([0xc3, 0xa9, 0, 0]));
        assert_eq!(press.state, State::Pressed.into());
        assert_eq!(release.key, press.key);
        assert_eq!(release.state, State::Released.into());
        assert_eq!(queue.text_chunk("中"), Ok(3));
        assert_eq!(
            queue.pop_for(InputKind::Keypad).unwrap().key,
            u32::from_ne_bytes([0xe4, 0xb8, 0xad, 0])
        );
    }

    #[test]
    fn long_text_can_be_retried_without_partial_characters() {
        let queue = InputQueue::new();
        let text = "中".repeat(400);
        let mut offset = 0;
        let mut characters = 0;
        while offset < text.len() {
            let accepted = queue.text_chunk(&text[offset..]).unwrap();
            assert!(accepted > 0 && text.is_char_boundary(offset + accepted));
            offset += accepted;
            while let Some(press) = queue.pop_for(InputKind::Keypad) {
                let release = queue.pop_for(InputKind::Keypad).unwrap();
                assert_eq!(press.state, State::Pressed.into());
                assert_eq!(release.state, State::Released.into());
                assert_eq!(press.key, release.key);
                characters += 1;
            }
        }
        assert_eq!(characters, 400);
    }

    #[test]
    fn unsupported_controls_do_not_enqueue_a_prefix() {
        let queue = InputQueue::new();
        assert_eq!(queue.text_chunk("a\nb"), Err(Error::InvalidParameter));
        assert!(queue.pop_for(InputKind::Keypad).is_none());
    }

    #[cfg(target_os = "linux")]
    fn in_lvgl_test_process(name: &str) -> bool {
        // LVGL owns process-global state; isolate it from other parallel unit tests.
        extern crate std;
        if std::env::var_os("XILA_INPUT_LVGL_TEST_CHILD").is_some() {
            return true;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg(alloc::format!("input::injection::tests::{name}"))
            .env("XILA_INPUT_LVGL_TEST_CHILD", "1")
            .output()
            .unwrap();
        let stdout = alloc::string::String::from_utf8_lossy(&output.stdout);
        // An unknown name filters out every test and still exits successfully.
        assert!(
            output.status.success() && stdout.contains(" 1 passed;"),
            "child test `{name}` did not run exactly once:\n{stdout}\n{}",
            alloc::string::String::from_utf8_lossy(&output.stderr),
        );
        false
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn injected_text_chunk_is_delivered_in_one_poll() {
        use crate::input::Input;

        if !in_lvgl_test_process("injected_text_chunk_is_delivered_in_one_poll") {
            return;
        }
        let _graphics = crate::manager::lock_for_test();
        unsafe {
            lvgl::lv_init();
            let display = lvgl::lv_display_create(32, 32);
            assert!(!display.is_null());
            let screen = lvgl::lv_display_get_screen_active(display);
            let textarea = lvgl::lv_textarea_create(screen);
            assert!(!textarea.is_null());
            let group = lvgl::lv_group_create();
            lvgl::lv_group_add_obj(group, textarea);
            lvgl::lv_group_set_default(group);

            let queue = InputQueue::new();
            let input = Input::new_virtual(queue.clone(), InputKind::Keypad, display).unwrap();
            let text = "hello world é中";
            assert_eq!(queue.text_chunk(text), Ok(text.len()));
            lvgl::lv_indev_read(lvgl::lv_indev_get_next(core::ptr::null_mut()));
            let value = core::ffi::CStr::from_ptr(lvgl::lv_textarea_get_text(textarea));
            assert_eq!(value.to_str().unwrap(), text);
            assert!(queue.pop_for(InputKind::Keypad).is_none());

            drop(input);
            lvgl::lv_group_delete(group);
            lvgl::lv_display_delete(display);
            lvgl::lv_deinit();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn injected_pointer_click_registers_in_one_poll() {
        use crate::input::Input;
        use core::ptr;

        unsafe extern "C" fn count_click(event: *mut lvgl::lv_event_t) {
            let count = unsafe { &*lvgl::lv_event_get_user_data(event).cast::<Cell<u32>>() };
            count.update(|count| count + 1);
        }

        if !in_lvgl_test_process("injected_pointer_click_registers_in_one_poll") {
            return;
        }
        let _graphics = crate::manager::lock_for_test();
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

            let queue = InputQueue::new();
            let input = Input::new_virtual(queue.clone(), InputKind::Pointer, display).unwrap();
            queue.pointer_click(Point::new(20, 20)).unwrap();
            lvgl::lv_indev_read(lvgl::lv_indev_get_next(ptr::null_mut()));
            assert_eq!(clicks.get(), 1);
            assert!(queue.pop_for(InputKind::Pointer).is_none());

            drop(input);
            lvgl::lv_display_delete(display);
            lvgl::lv_deinit();
        }
    }

    #[test]
    fn pointer_fallback_does_not_overtake_queued_keys() {
        let queue = InputQueue::new();
        queue.key_press(Key::Enter).unwrap();
        queue.pointer_move(Point::new(5, 6)).unwrap();
        queue.pointer_button(State::Pressed).unwrap();

        // A key is ahead, so the pointer keeps reporting what LVGL already saw.
        assert!(queue.pop_for(InputKind::Pointer).is_none());
        let pointer = queue.current_pointer();
        assert_eq!(pointer.get_point(), &Point::default());
        assert_eq!(pointer.get_touch(), &State::Released);

        queue.pop_for(InputKind::Keypad).unwrap();
        queue.pop_for(InputKind::Keypad).unwrap();
        queue.pop_for(InputKind::Pointer).unwrap();
        let pressed = queue.pop_for(InputKind::Pointer).unwrap();
        assert_eq!(pressed.state, State::Pressed.into());
        let pointer = queue.current_pointer();
        assert_eq!(pointer.get_point(), &Point::new(5, 6));
        assert_eq!(pointer.get_touch(), &State::Pressed);
    }

    #[test]
    fn key_press_is_not_partially_queued() {
        let queue = InputQueue::new();
        for _ in 0..INPUT_EVENT_QUEUE_CAPACITY - 1 {
            queue.key(Key::Enter, State::Released).unwrap();
        }
        assert_eq!(queue.key_press(Key::Enter), Err(Error::AlreadyInUse));
        for _ in 0..INPUT_EVENT_QUEUE_CAPACITY - 1 {
            queue.pop_for(InputKind::Keypad).unwrap();
        }
        assert!(queue.pop_for(InputKind::Keypad).is_none());
        queue.key_press(Key::Enter).unwrap();
        assert_eq!(
            queue.pop_for(InputKind::Keypad).unwrap().state,
            State::Pressed.into()
        );
        assert_eq!(
            queue.pop_for(InputKind::Keypad).unwrap().state,
            State::Released.into()
        );
    }

    #[test]
    fn injected_key_queue_preserves_press_release_order() {
        let queue = InputQueue::new();
        queue.key(Key::Enter, State::Pressed).unwrap();
        queue.key(Key::Enter, State::Released).unwrap();
        queue.pointer_move(Point::default()).unwrap();
        queue.key(Key::Enter, State::Pressed).unwrap();

        let press = queue.pop_for(InputKind::Keypad).unwrap();
        let release = queue.pop_for(InputKind::Keypad).unwrap();
        assert_eq!(press.key, u32::from(Key::Enter));
        assert_eq!(press.state, State::Pressed.into());
        assert!(press.continue_reading);
        assert_eq!(release.key, u32::from(Key::Enter));
        assert_eq!(release.state, State::Released.into());
        assert!(!release.continue_reading);
        assert!(queue.pop_for(InputKind::Keypad).is_none());
        let pointer = queue.pop_for(InputKind::Pointer).unwrap();
        assert!(!pointer.continue_reading);
        let press = queue.pop_for(InputKind::Keypad).unwrap();
        assert!(!press.continue_reading);
    }

    #[test]
    fn injected_text_expands_ascii_and_rejects_non_ascii() {
        let queue = InputQueue::new();
        assert_eq!(queue.text("OK"), Ok(2));
        assert_eq!(queue.text("é"), Err(Error::InvalidParameter));
        for expected in [
            (b'O', State::Pressed),
            (b'O', State::Released),
            (b'K', State::Pressed),
            (b'K', State::Released),
        ] {
            let event = queue.pop_for(InputKind::Keypad).unwrap();
            assert_eq!(event.key, u32::from(Key::Character(expected.0)));
            assert_eq!(event.state, expected.1.into());
        }
        assert!(queue.pop_for(InputKind::Keypad).is_none());
    }

    #[test]
    fn injected_key_queue_returns_busy_at_capacity() {
        let queue = InputQueue::new();
        for _ in 0..INPUT_EVENT_QUEUE_CAPACITY {
            queue.key(Key::Enter, State::Pressed).unwrap();
        }
        assert_eq!(
            queue.key(Key::Enter, State::Released),
            Err(Error::AlreadyInUse)
        );
    }
}
