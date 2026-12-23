use device::screen::Point;

use crate::lvgl;

use super::{Key, State};

/// Marks a key code that names a key, not a character.
const NAMED_KEY: u16 = 0x100;

shared::plain_data! {
    /// One read of an input device.
    ///
    /// A driver writes it as bytes, so every field is an integer: all byte
    /// patterns are valid. Use the accessors to read and write the values.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct InputData {
        pub point: Point,
        /// A character, or an LVGL key code with bit 8 set. See [`InputData::get_key`].
        pub key: u16,
        /// Vertical wheel steps for this read. Positive values scroll toward the top.
        /// Report zero on reads without wheel movement.
        pub wheel_delta: i16,
        /// `1` is pressed. All other values are released. See [`InputData::get_touch`].
        pub state: u8,
        /// Not zero when another queued event is ready to read. See [`InputData::get_continue`].
        pub r#continue: u8,
    }
}

const fn encode_key(key: Key) -> u16 {
    let code = match key {
        Key::Character(character) => return character as u16,
        Key::Up => lvgl::lv_key_t_LV_KEY_UP,
        Key::Down => lvgl::lv_key_t_LV_KEY_DOWN,
        Key::Right => lvgl::lv_key_t_LV_KEY_RIGHT,
        Key::Left => lvgl::lv_key_t_LV_KEY_LEFT,
        Key::Escape => lvgl::lv_key_t_LV_KEY_ESC,
        Key::Delete => lvgl::lv_key_t_LV_KEY_DEL,
        Key::Backspace => lvgl::lv_key_t_LV_KEY_BACKSPACE,
        Key::Enter => lvgl::lv_key_t_LV_KEY_ENTER,
        Key::Next => lvgl::lv_key_t_LV_KEY_NEXT,
        Key::Previous => lvgl::lv_key_t_LV_KEY_PREV,
        Key::Home => lvgl::lv_key_t_LV_KEY_HOME,
        Key::End => lvgl::lv_key_t_LV_KEY_END,
    };
    NAMED_KEY | code as u16
}

impl InputData {
    pub const fn new(point: Point, state: State, key: Key, r#continue: bool) -> Self {
        Self {
            point,
            key: encode_key(key),
            wheel_delta: 0,
            state: state as u8,
            r#continue: r#continue as u8,
        }
    }

    pub const fn default_constant() -> Self {
        Self::new(Point::new(0, 0), State::Released, Key::Character(0), false)
    }

    /// Set after consuming an event only if another queued event is ready to read.
    pub const fn get_continue(&self) -> bool {
        self.r#continue != 0
    }

    pub const fn get_point(&self) -> &Point {
        &self.point
    }

    pub const fn get_touch(&self) -> &State {
        if self.state == State::Pressed as u8 {
            &State::Pressed
        } else {
            &State::Released
        }
    }

    pub fn get_key(&self) -> Key {
        // `Key::from` gives `Character` for a code that has no name.
        if self.key & NAMED_KEY != 0 {
            Key::from(u32::from(self.key & !NAMED_KEY))
        } else {
            Key::Character(self.key as u8)
        }
    }

    pub const fn set_continue(&mut self, r#continue: bool) {
        self.r#continue = r#continue as u8;
    }

    pub fn set_point(&mut self, point: Point) {
        self.point = point;
    }

    pub fn set_state(&mut self, touch: State) {
        self.state = touch.into();
    }

    pub fn set_key(&mut self, key: Key) {
        self.key = encode_key(key);
    }

    pub fn set(&mut self, point: Point, touch: State) {
        self.point = point;
        self.set_state(touch);
    }
}

impl TryFrom<&mut [u8]> for &mut InputData {
    type Error = ();

    fn try_from(value: &mut [u8]) -> Result<Self, Self::Error> {
        if value.len() != size_of::<InputData>() {
            return Err(());
        }
        let pointer = value.as_mut_ptr().cast::<InputData>();
        if !pointer.is_aligned() {
            return Err(());
        }
        // SAFETY: the size and the alignment are checked, the reference keeps the
        // exclusive borrow of `value`, and all byte patterns are valid.
        Ok(unsafe { &mut *pointer })
    }
}

impl AsMut<[u8]> for InputData {
    fn as_mut(&mut self) -> &mut [u8] {
        // SAFETY: the structure has no padding and all byte patterns are valid.
        unsafe {
            core::slice::from_raw_parts_mut((self as *mut Self).cast::<u8>(), size_of::<Self>())
        }
    }
}

impl From<InputData> for lvgl::lv_indev_data_t {
    fn from(value: InputData) -> lvgl::lv_indev_data_t {
        let mut input_device_data = lvgl::lv_indev_data_t::default();

        let state = value.get_touch();

        let point = value.get_point();
        input_device_data.point = lvgl::lv_point_t {
            x: point.x as i32,
            y: point.y as i32,
        };

        input_device_data.state = (*state).into();
        input_device_data.key = value.get_key().into();
        input_device_data.continue_reading = value.get_continue();

        input_device_data
    }
}
