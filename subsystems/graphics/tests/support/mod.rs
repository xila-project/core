#![allow(dead_code)]

use core::task::{Context, Poll};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{Manager, input::InputKind};
use shared::AnyByLayout;

/// No-op display mock that reports `resolution` and accepts any flush.
pub struct PlainScreen {
    resolution: Point,
    empty_read: bool,
}

impl PlainScreen {
    pub const fn new(resolution: Point) -> Self {
        Self {
            resolution,
            empty_read: false,
        }
    }

    pub const fn with_empty_read(resolution: Point) -> Self {
        Self {
            resolution,
            empty_read: true,
        }
    }
}

impl MountOperations for PlainScreen {}
impl DirectCharacterDevice for PlainScreen {}
impl DirectBaseOperations for PlainScreen {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(if self.empty_read {
            Ok(0)
        } else {
            Err(io_error::Kind::Unsupported)
        })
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
            GET_RESOLUTION::IDENTIFIER => {
                GET_RESOLUTION::cast_output(output).map(|resolution| *resolution = self.resolution)
            }
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

/// Create a leaked time manager and initialize an owned graphics manager over `screen`.
pub async fn initialize_owned_with_screen(
    screen: &'static dyn DirectCharacterDevice,
    inputs: &[(&'static dyn DirectCharacterDevice, InputKind)],
    buffer_size: usize,
) -> (&'static time::Manager<'static>, Manager) {
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let manager =
        graphics::initialize_with_input_devices(time, screen, inputs, buffer_size, false).await;
    (time, manager)
}

/// Create a leaked time manager and initialize a leaked graphics manager over `screen`.
pub async fn initialize_with_screen(
    screen: &'static dyn DirectCharacterDevice,
    inputs: &[(&'static dyn DirectCharacterDevice, InputKind)],
    buffer_size: usize,
) -> (&'static time::Manager<'static>, &'static Manager) {
    let (time, manager) = initialize_owned_with_screen(screen, inputs, buffer_size).await;
    (time, Box::leak(Box::new(manager)))
}

/// Initialize an owned graphics manager over [`graphics::headless_screen::HeadlessScreenDevice`].
pub async fn initialize_owned_headless(
    resolution: Point,
    inputs: &[(&'static dyn DirectCharacterDevice, InputKind)],
    buffer_size: usize,
) -> (&'static time::Manager<'static>, Manager) {
    let screen = Box::leak(Box::new(
        graphics::headless_screen::HeadlessScreenDevice::new(resolution).unwrap(),
    ));
    initialize_owned_with_screen(screen, inputs, buffer_size).await
}

/// Initialize a leaked graphics manager over [`graphics::headless_screen::HeadlessScreenDevice`].
pub async fn initialize_headless(
    resolution: Point,
    inputs: &[(&'static dyn DirectCharacterDevice, InputKind)],
    buffer_size: usize,
) -> (&'static time::Manager<'static>, &'static Manager) {
    let (time, manager) = initialize_owned_headless(resolution, inputs, buffer_size).await;
    (time, Box::leak(Box::new(manager)))
}
