#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

#[cfg(feature = "headless_screen")]
extern crate std;

embedded_i18n::i18n!("locales");

pub mod appearance;
pub mod call;
pub mod color;
#[cfg(feature = "file_browser")]
pub mod file_browser;
pub mod fonts;
#[cfg(feature = "headless_screen")]
pub mod headless_screen;
pub mod input;
#[cfg(feature = "user_interface_inspection")]
pub mod inspection;
pub mod invalidation;
pub mod logo;
pub mod lvgl;
#[cfg(feature = "modal_dialog")]
pub mod modal_dialog;
pub mod page;
#[cfg(feature = "user_interface_inspection")]
pub mod screenshot;
pub mod symbol;
pub mod theme;

mod display;
mod draw_buffer;
mod error;
mod event;
mod event_queue;
mod icon_text;
mod input_group;
mod macros;
mod manager;
#[cfg(any(feature = "file_browser", feature = "modal_dialog"))]
mod modal_focus;
mod on_screen_keyboard;
#[cfg(feature = "screen_idle")]
mod screen_idle;
mod stubs;
mod window;

// The screen capture and the headless screen accept the same largest area. The
// limit is here because each of them builds without the other.
#[cfg(any(feature = "headless_screen", feature = "user_interface_inspection"))]
const MAXIMUM_SCREEN_PIXELS: usize = 2_073_600;

// The raw LVGL helpers use this type through the crate root.
use device::screen::Point;

pub use display::Display;
pub use draw_buffer::{
    Buffer, DRAW_BUFFER_ALIGNMENT, get_minimal_buffer_size, get_recommended_buffer_size,
};
pub use error::{Error, Result};
pub use event::{Event, EventKind};
pub use event_queue::WINDOW_EVENT_QUEUE_CAPACITY;
#[cfg(feature = "file_browser")]
pub use file_browser::{
    FileBrowser, FileBrowserMode, FileBrowserSort, FileBrowserStatus, get_file_browser_class,
};
pub use input_group::InputGroup;
pub use manager::{
    GraphicsGuard, Manager, ffi_manager, initialize, initialize_with_input_devices,
    set_ffi_manager, try_ffi_manager,
};
#[cfg(feature = "user_interface_inspection")]
pub use manager::{UI_TREE_MAX_DEPTH, UI_TREE_MAX_ELEMENTS};
#[cfg(feature = "keyboard_layouts")]
pub use on_screen_keyboard::KeyboardLayout;
#[cfg(feature = "screen_idle")]
pub use screen_idle::ScreenState;
pub use window::{OwnedWindow, Window};
