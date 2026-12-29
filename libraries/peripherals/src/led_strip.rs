//! Hardware contract for one addressable LED strip.

use io_error::{Kind, Result};

/// A previous frame is still transmitting. Wait for readiness and try again.
pub const BUSY: Kind = Kind::WouldBlock;

/// LED controller chip family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipType {
    /// WS2812 and WS2812B RGB LEDs (800 kHz, 3 channels).
    Ws2812,
    /// SK6812 RGB LEDs (800 kHz, 3 channels).
    Sk6812Rgb,
    /// SK6812 RGBW LEDs (800 kHz, 4 channels).
    Sk6812Rgbw,
}

impl ChipType {
    pub const fn channels(self) -> u8 {
        match self {
            Self::Ws2812 | Self::Sk6812Rgb => 3,
            Self::Sk6812Rgbw => 4,
        }
    }
}

/// Wire byte order for one LED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorOrder {
    Rgb,
    Grb,
    Bgr,
    Rgbw,
    Grbw,
}

impl ColorOrder {
    pub const fn channels(self) -> u8 {
        match self {
            Self::Rgb | Self::Grb | Self::Bgr => 3,
            Self::Rgbw | Self::Grbw => 4,
        }
    }
}

/// Fixed hardware configuration of one strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Configuration {
    pub led_count: u16,
    pub color_order: ColorOrder,
    pub chip_type: ChipType,
}

impl Configuration {
    pub const fn byte_length(self) -> Option<usize> {
        if self.led_count == 0 || self.chip_type.channels() != self.color_order.channels() {
            return None;
        }
        (self.led_count as usize).checked_mul(self.color_order.channels() as usize)
    }
}

/// Scales a channel byte by `brightness` with rounded integer arithmetic (`u16` max: `65152`).
pub const fn scale_channel(value: u8, brightness: u8) -> u8 {
    (((value as u16) * (brightness as u16) + 127) / 255) as u8
}

/// Lower-half contract for one addressable LED strip.
///
/// The driver owns the single wire frame buffer. The caller borrows it with
/// [`Self::frame`], encodes scaled bytes in wire color order, and calls
/// [`Self::start`] to begin transmission without waiting on the executor.
pub trait LedStrip {
    fn configuration(&self) -> Configuration;

    /// Returns false only if a later transition to true invokes the callback.
    fn ready(&self) -> bool {
        true
    }

    /// Invoke the callback from task context only. An interrupt handler must
    /// defer notification because the readiness hub can free waiter storage.
    fn set_readiness_callback(&mut self, _notify: fn()) {}

    /// Lends the driver's wire frame buffer. Returns [`BUSY`] while active.
    fn frame(&mut self) -> Result<&mut [u8]>;

    /// Starts transmitting the frame buffer and returns without waiting. Returns
    /// [`Kind::InvalidArgument`] for a frame length that the hardware cannot send.
    fn start(&mut self) -> Result<()>;
}

#[cfg(feature = "mock")]
mod mock;
#[cfg(feature = "mock")]
pub use mock::{LedStripMock, LedStripMockState};
