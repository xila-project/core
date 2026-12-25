//! Type on each layout of the system on-screen keyboard with an injected pointer.
#![cfg(target_os = "linux")]

testing_support::instantiate_global_allocator!();

use core::{
    ffi::CStr,
    future::{Future, pending},
    pin::pin,
    task::{Context, Poll, Waker},
    time::Duration,
};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{KeyboardLayout, Manager, lvgl, symbol};
use shared::AnyByLayout;

/// The narrowest screen that shows the keyboard.
const WIDTH: i16 = 320;
const HEIGHT: i16 = 240;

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
                .map(|resolution| *resolution = Point::new(WIDTH, HEIGHT)),
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

/// Run turns of the graphics loop until `condition` is true.
fn run_until(manager: &Manager, what: &str, mut condition: impl FnMut() -> bool) {
    for _ in 0..400 {
        let turn = pin!(manager.r#loop(|_| pending::<()>()));
        assert!(
            turn.poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        if manager.with_lvgl_sync(|_| Ok(condition())).unwrap() {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("timeout: {what}");
}

struct Fixture {
    manager: &'static Manager,
    field: *mut lvgl::lv_obj_t,
    keyboard: *mut lvgl::lv_obj_t,
}

impl Fixture {
    fn new() -> Self {
        let time = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let manager: &'static Manager = Box::leak(Box::new(task::block_on(
            graphics::initialize_with_input_devices(time, &Screen, &[], 32 * 1024, false),
        )));
        task::block_on(manager.enable_on_screen_keyboard());
        let field = manager
            .with_lvgl_sync(|_| unsafe {
                let field = lvgl::lv_textarea_create(lvgl::lv_screen_active());
                lvgl::lv_obj_set_size(field, lvgl::lv_pct(90), 60);
                lvgl::lv_obj_align(field, lvgl::lv_align_t_LV_ALIGN_TOP_MID, 0, 10);
                Ok(field)
            })
            .unwrap();
        task::block_on(manager.click_ui(Some("lv_textarea"), None, None, None)).unwrap();
        let top = manager
            .with_lvgl_sync(|_| Ok(unsafe { lvgl::lv_layer_top() }))
            .unwrap();
        run_until(manager, "the keyboard opens", || unsafe {
            lvgl::lv_obj_get_child_count(top) == 1
        });
        let keyboard = manager
            .with_lvgl_sync(|_| Ok(unsafe { lvgl::lv_obj_get_child(top, 0) }))
            .unwrap();
        Self {
            manager,
            field,
            keyboard,
        }
    }

    fn select(&self, layout: KeyboardLayout) {
        task::block_on(async {
            let mut guard = self.manager.lock().await;
            self.manager.set_keyboard_layout(&mut guard, layout).await;
        });
    }

    fn click(&self, key: &str) {
        task::block_on(self.manager.click_ui(None, None, None, Some(key)))
            .unwrap_or_else(|error| panic!("no key {key:?}: {error}"));
    }

    /// Press a key that changes the page.
    fn switch(&self, key: &str) {
        let map = self.map();
        self.click(key);
        run_until(self.manager, key, || self.map_unlocked() != map);
        self.settle();
    }

    /// Open the keyboard again on a screen with this size and density, and
    /// check its height and the height of its keys on the accent page.
    fn check_height(&self, width: i32, height: i32, density: i32, expected: i32) {
        self.click(symbol::KEYBOARD.to_str().unwrap());
        run_until(self.manager, "the keyboard closes", || self.is_hidden());
        self.settle();
        self.manager
            .with_lvgl_sync(|_| unsafe {
                let display = lvgl::lv_display_get_default();
                // The theme calculates its gaps at the resolution event only:
                // set the density first.
                lvgl::lv_display_set_dpi(display, density);
                lvgl::lv_display_set_resolution(display, width, height);
                Ok(())
            })
            .unwrap();
        task::block_on(self.manager.click_ui(Some("lv_textarea"), None, None, None)).unwrap();
        run_until(self.manager, "the keyboard opens again", || {
            !self.is_hidden()
        });
        self.settle();
        self.switch("àâ");
        self.manager
            .with_lvgl_sync(|_| unsafe {
                lvgl::lv_obj_update_layout(self.keyboard);
                assert_eq!(lvgl::lv_obj_get_height(self.keyboard), expected);
                let mut key = lvgl::lv_keyboard_get_map_array(self.keyboard);
                let mut rows = 1;
                while !CStr::from_ptr(*key).is_empty() {
                    rows += i32::from(CStr::from_ptr(*key) == c"\n");
                    key = key.add(1);
                }
                let part = lvgl::LV_PART_MAIN;
                let gaps = lvgl::lv_obj_get_style_pad_top(self.keyboard, part)
                    + lvgl::lv_obj_get_style_pad_bottom(self.keyboard, part)
                    + (rows - 1) * lvgl::lv_obj_get_style_pad_row(self.keyboard, part);
                let font = lvgl::lv_obj_get_style_text_font(self.keyboard, lvgl::LV_PART_ITEMS);
                let key_height = (expected - gaps) / rows;
                assert!(
                    key_height >= lvgl::lv_font_get_line_height(font),
                    "a key of {key_height} pixels on {rows} rows"
                );
                Ok(())
            })
            .unwrap();
        self.switch("abc");
    }

    fn is_hidden(&self) -> bool {
        unsafe { lvgl::lv_obj_has_flag(self.keyboard, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN) }
    }

    /// Press the keys and compare the text of the field.
    fn types(&self, keys: &[&str], expected: &str) {
        self.manager
            .with_lvgl_sync(|_| {
                unsafe { lvgl::lv_textarea_set_text(self.field, c"".as_ptr()) };
                Ok(())
            })
            .unwrap();
        for key in keys {
            let before = self.manager.with_lvgl_sync(|_| Ok(self.text())).unwrap();
            self.click(key);
            run_until(self.manager, key, || self.text() != before);
            self.settle();
        }
        assert_eq!(
            self.manager.with_lvgl_sync(|_| Ok(self.text())).unwrap(),
            expected
        );
    }

    /// Wait until LVGL has read the release of the pointer.
    fn settle(&self) {
        run_until(self.manager, "the pointer is released", || unsafe {
            let mut input = lvgl::lv_indev_get_next(core::ptr::null_mut());
            while !input.is_null() {
                if lvgl::lv_indev_get_state(input) == lvgl::lv_indev_state_t_LV_INDEV_STATE_PRESSED
                {
                    return false;
                }
                input = lvgl::lv_indev_get_next(input);
            }
            true
        });
    }

    fn text(&self) -> String {
        unsafe { CStr::from_ptr(lvgl::lv_textarea_get_text(self.field)) }
            .to_str()
            .unwrap()
            .into()
    }

    fn map_unlocked(&self) -> usize {
        unsafe { lvgl::lv_keyboard_get_map_array(self.keyboard) as usize }
    }

    fn map(&self) -> usize {
        self.manager
            .with_lvgl_sync(|_| Ok(self.map_unlocked()))
            .unwrap()
    }

    /// The font of the keys has a glyph for each character of the page.
    fn check_glyphs(&self) {
        self.manager
            .with_lvgl_sync(|_| unsafe {
                let font = lvgl::lv_obj_get_style_text_font(self.keyboard, lvgl::LV_PART_ITEMS);
                let mut key = lvgl::lv_keyboard_get_map_array(self.keyboard);
                loop {
                    let text = CStr::from_ptr(*key).to_str().unwrap();
                    if text.is_empty() {
                        break;
                    }
                    for character in text.chars().filter(|character| *character != '\n') {
                        let mut glyph = lvgl::lv_font_glyph_dsc_t::default();
                        assert!(
                            lvgl::lv_font_get_glyph_dsc(font, &mut glyph, character.into(), 0)
                                && glyph.is_placeholder() == 0,
                            "no glyph for {character:?}"
                        );
                    }
                    key = key.add(1);
                }
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn each_layout_types_its_letters_and_accents() {
    let fixture = Fixture::new();
    assert_eq!(KeyboardLayout::DEFAULT, KeyboardLayout::Qwerty);

    for &layout in KeyboardLayout::AVAILABLE {
        fixture.select(layout);
        fixture.check_glyphs();
        fixture.switch("ABC");
        fixture.check_glyphs();
        fixture.switch("àâ");
        fixture.check_glyphs();
        fixture.types(&["É"], "É");
        fixture.switch("abc");
        fixture.switch("àâ");
        fixture.check_glyphs();
        // The key of the page returns to the letters without an accent.
        fixture.switch("abc");
        let first_letter = match layout {
            KeyboardLayout::Azerty => "a",
            _ => "q",
        };
        // The page of digits returns to the letters of the layout.
        fixture.switch("1#");
        fixture.types(&["1"], "1");
        fixture.switch("abc");
        fixture.types(&[first_letter], first_letter);
    }

    fixture.select(KeyboardLayout::Azerty);
    fixture.types(&["l", "'"], "l'");
    fixture.switch("àâ");
    // One accent, then the letters again.
    fixture.types(&["é", "t"], "ét");

    // A keyboard that was hidden on the accent page opens on the letters.
    fixture.switch("àâ");
    fixture.click(symbol::KEYBOARD.to_str().unwrap());
    let is_hidden = || unsafe {
        lvgl::lv_obj_has_flag(fixture.keyboard, lvgl::lv_obj_flag_t_LV_OBJ_FLAG_HIDDEN)
    };
    run_until(fixture.manager, "the keyboard closes", is_hidden);
    fixture.settle();
    task::block_on(
        fixture
            .manager
            .click_ui(Some("lv_textarea"), None, None, None),
    )
    .unwrap();
    run_until(fixture.manager, "the keyboard opens again", || !is_hidden());
    fixture.settle();
    fixture.types(&["a"], "a");

    // Four rows of 40 density-independent pixels, at most half of the screen.
    fixture.check_height(480, 320, 165, 160);
    fixture.check_height(320, 480, 217, 216);
    fixture.check_height(320, 240, 130, 120);

    // The change applies to a visible keyboard, and not to other keyboards.
    fixture.select(KeyboardLayout::Qwertz);
    fixture.types(&["ü", "b", "e", "r"], "über");
    fixture.types(&["ß"], "ß");
    fixture
        .manager
        .with_lvgl_sync(|_| unsafe {
            let other = lvgl::lv_keyboard_create(lvgl::lv_screen_active());
            let key = CStr::from_ptr(lvgl::lv_keyboard_get_button_text(other, 6));
            assert_eq!(key, c"y");
            lvgl::lv_obj_delete(other);
            Ok(())
        })
        .unwrap();
}
