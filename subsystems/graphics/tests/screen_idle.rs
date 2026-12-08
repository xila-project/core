//! The graphics loop dims and turns off the backlight after the configured
//! idle time, and the first input after a blank wakes the screen without
//! reaching the interface.
#![cfg(all(target_os = "linux", feature = "screen_idle"))]

testing_support::instantiate_global_allocator!();

use core::task::{Context, Poll};
use device::screen::{
    BRIGHTNESS_FULL, GET_BRIGHTNESS, GET_RESOLUTION, Point, SET_BRIGHTNESS, SET_DRAWING_AREA,
    WAS_RESIZED,
};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::appearance::{Appearance, ScreenIdle};
use graphics::input::{InputData, InputKind, Key, State};
use graphics::{Manager, ScreenState, lvgl};
use portable_atomic::{AtomicU8, AtomicUsize, Ordering};
use shared::AnyByLayout;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct Screen {
    level: AtomicU8,
}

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
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<io_error::Result<()>> {
        Poll::Ready(match command {
            GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                .map(|resolution| *resolution = Point::new(320, 240)),
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            GET_BRIGHTNESS::IDENTIFIER => GET_BRIGHTNESS::cast_output(output)
                .map(|level| *level = self.level.load(Ordering::Relaxed)),
            SET_BRIGHTNESS::IDENTIFIER => SET_BRIGHTNESS::cast_input(input)
                .map(|level| self.level.store(*level, Ordering::Relaxed)),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

/// A pointer that returns the queued reads, then a released pointer.
struct Pointer(Mutex<VecDeque<InputData>>);

impl MountOperations for Pointer {}
impl DirectCharacterDevice for Pointer {}
impl DirectBaseOperations for Pointer {
    fn read(
        &self,
        _: &mut Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> Poll<io_error::Result<usize>> {
        let Some(event) = self.0.lock().unwrap().pop_front() else {
            return Poll::Ready(Ok(0));
        };
        let data: &mut InputData = buffer.try_into().unwrap();
        *data = event;
        Poll::Ready(Ok(buffer.len()))
    }
    fn write(&self, _: &mut Context<'_>, _: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }
}

static SCREEN: Screen = Screen {
    level: AtomicU8::new(BRIGHTNESS_FULL),
};
static POINTER: Pointer = Pointer(Mutex::new(VecDeque::new()));
static PRESSES: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn count_press(_: *mut lvgl::lv_event_t) {
    PRESSES.fetch_add(1, Ordering::Relaxed);
}

#[cfg(feature = "pointer_wheel")]
static WHEEL_STEPS: AtomicUsize = AtomicUsize::new(0);

#[cfg(feature = "pointer_wheel")]
unsafe extern "C" fn count_wheel(_: *mut lvgl::lv_event_t) {
    WHEEL_STEPS.fetch_add(1, Ordering::Relaxed);
}

#[cfg(feature = "pointer_wheel")]
fn wheel_step() {
    POINTER.0.lock().unwrap().push_back(InputData {
        wheel_delta: 1,
        ..InputData::new(
            Point::new(100, 100),
            State::Released,
            Key::Character(0),
            false,
        )
    });
}

fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timeout waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn touch(states: &[State]) {
    let mut queue = POINTER.0.lock().unwrap();
    queue.extend(
        states
            .iter()
            .map(|state| InputData::new(Point::new(100, 100), *state, Key::Character(0), false)),
    );
}

#[test]
fn the_backlight_dims_and_turns_off_and_the_waking_touch_is_withheld() {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager: &'static Manager = Box::leak(Box::new(task::block_on(
        graphics::initialize_with_input_devices(
            time,
            &SCREEN,
            &[(&POINTER, InputKind::Pointer)],
            1024,
            false,
        ),
    )));
    // A button that covers the screen counts the presses that reach it.
    task::block_on(async {
        let _guard = manager.lock().await;
        // SAFETY: the graphics lock is held and LVGL is initialized.
        unsafe {
            #[cfg(feature = "pointer_wheel")]
            lvgl::lv_display_add_event_cb(
                lvgl::lv_display_get_default(),
                Some(count_wheel),
                lvgl::lv_event_code_t_LV_EVENT_ROTARY,
                core::ptr::null_mut(),
            );
            let button = lvgl::lv_button_create(lvgl::lv_screen_active());
            lvgl::lv_obj_set_size(button, 320, 240);
            lvgl::lv_obj_add_event_cb(
                button,
                Some(count_press),
                lvgl::lv_event_code_t_LV_EVENT_PRESSED,
                core::ptr::null_mut(),
            );
        }
    });
    std::thread::spawn(|| {
        task::block_on(manager.r#loop(|duration| async move { std::thread::sleep(duration) }))
    });

    let appearance = Appearance {
        screen_idle: ScreenIdle {
            dim_seconds: 1,
            off_seconds: 3,
        },
        ..Appearance::default()
    };
    task::block_on(async {
        let mut guard = manager.lock().await;
        appearance.apply(manager, &mut guard).await.unwrap();
    });
    assert_eq!(manager.get_screen_state(), ScreenState::Awake);
    assert_eq!(SCREEN.level.load(Ordering::Relaxed), BRIGHTNESS_FULL);

    // Idle: dim to a quarter, then turn off.
    wait_until("dimming", || {
        manager.get_screen_state() == ScreenState::Dimmed
    });
    assert_eq!(SCREEN.level.load(Ordering::Relaxed), BRIGHTNESS_FULL / 4);
    wait_until("the backlight to go off", || {
        manager.get_screen_state() == ScreenState::Off
    });
    assert_eq!(SCREEN.level.load(Ordering::Relaxed), 0);

    // A touch on the dark screen wakes it and does not
    // reach the interface, not even its later reads while the finger is down.
    touch(&[
        State::Pressed,
        State::Pressed,
        State::Pressed,
        State::Released,
    ]);
    wait_until("the wake", || {
        SCREEN.level.load(Ordering::Relaxed) == BRIGHTNESS_FULL
    });
    wait_until("the touch to end", || POINTER.0.lock().unwrap().is_empty());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(manager.get_screen_state(), ScreenState::Awake);
    assert_eq!(PRESSES.load(Ordering::Relaxed), 0);

    // A touch on the awake screen is delivered, and keeps the screen awake.
    touch(&[State::Pressed, State::Released]);
    wait_until("the press", || PRESSES.load(Ordering::Relaxed) == 1);

    // A touch on the dimmed screen wakes it and is delivered.
    wait_until("dimming again", || {
        manager.get_screen_state() == ScreenState::Dimmed
    });
    touch(&[State::Pressed, State::Released]);
    wait_until("the second press", || PRESSES.load(Ordering::Relaxed) == 2);
    wait_until("the wake from dimming", || {
        SCREEN.level.load(Ordering::Relaxed) == BRIGHTNESS_FULL
    });

    // A level chosen while the backlight is off applies on wake.
    wait_until("the backlight to go off again", || {
        manager.get_screen_state() == ScreenState::Off
    });
    task::block_on(manager.set_brightness(120)).unwrap();
    assert_eq!(SCREEN.level.load(Ordering::Relaxed), 0);
    touch(&[State::Pressed, State::Released]);
    wait_until("the chosen level", || {
        SCREEN.level.load(Ordering::Relaxed) == 120
    });

    #[cfg(feature = "pointer_wheel")]
    {
        wait_until("the backlight to go off before the wheel step", || {
            manager.get_screen_state() == ScreenState::Off
        });
        wheel_step();
        wait_until("the wheel wake", || {
            manager.get_screen_state() == ScreenState::Awake
        });
        assert_eq!(WHEEL_STEPS.load(Ordering::Relaxed), 0);
        wheel_step();
        wait_until("the awake wheel step", || {
            WHEEL_STEPS.load(Ordering::Relaxed) == 1
        });
    }

    // Zero timeouts never blank the screen.
    task::block_on(async {
        let mut guard = manager.lock().await;
        Appearance::default()
            .apply(manager, &mut guard)
            .await
            .unwrap();
    });
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(manager.get_screen_state(), ScreenState::Awake);
    assert_eq!(SCREEN.level.load(Ordering::Relaxed), BRIGHTNESS_FULL);
}
