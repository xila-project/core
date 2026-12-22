//! Inter-IC Sound (I2S) contract.
//!
//! This contract is Xila-owned because embedded-hal 1.0 has no I2S trait. A
//! controller streams interleaved PCM frames through buffers that it owns,
//! usually the DMA buffers of the hardware. [`I2sController::write_with`] and
//! [`I2sController::read_with`] lend those buffers to the caller, so a producer
//! can write samples directly into DMA memory and a consumer can read them
//! from it, without an intermediate copy.
//!
//! Every method is one synchronous attempt and must return without waiting
//! for the hardware.
//!
//! # Transfer blocks
//!
//! A controller can send samples in transfer blocks of a fixed size, usually
//! one DMA descriptor. Such a controller:
//!
//! - holds accepted samples until their block is full;
//! - can wait for more than one full block before its first transfer;
//! - can discard a partly filled block at an underrun or at [`I2sController::stop`].
//!   [`I2sController::write_with`] accepted those samples, but they are never
//!   sent.
//!
//! No operation waits until the queued samples are sent (core#1295). A
//! producer that needs its last samples on the wire writes whole frames of
//! silence after them, at least [`Capabilities::transmit_buffer_bytes`]
//! bytes in total (rounded up to whole frames). The last samples are then in
//! full blocks, which the controller sends before it can underrun.

#[cfg(feature = "mock")]
mod mock;

#[cfg(feature = "mock")]
pub use mock::{I2sMock, I2sMockLine};

/// Frame format on the wire.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standard {
    /// Word select changes one bit clock before the first data bit.
    Philips = 0,
    /// Word select changes with the first data bit (MSB format).
    LeftJustified = 1,
    /// One-bit word select pulse before the first slot (DSP mode A).
    PcmShort = 2,
    /// Word select stays active for the first slot (DSP mode B).
    PcmLong = 3,
}

/// Which device drives the bit clock and the word select signal.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// This controller drives the clocks.
    Controller = 0,
    /// The other device drives the clocks.
    Target = 1,
}

/// Directions of a stream. Bit 0 is transmit and bit 1 is receive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Directions(pub u8);

impl Directions {
    pub const NONE: Self = Self(0);
    pub const TRANSMIT: Self = Self(1 << 0);
    pub const RECEIVE: Self = Self(1 << 1);
    pub const BOTH: Self = Self(Self::TRANSMIT.0 | Self::RECEIVE.0);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// Stream format and role. Samples in memory are little-endian integers of
/// `sample_bits / 8` bytes, interleaved by channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Configuration {
    pub standard: Standard,
    pub role: Role,
    /// Frames each second.
    pub sample_rate: u32,
    /// 8, 16, 24 or 32.
    pub sample_bits: u8,
    /// Bit clocks for each slot on the wire, at least `sample_bits`.
    pub slot_bits: u8,
    /// Slots in each frame, 1 to 16. One channel sends the same sample in
    /// both slots of a stereo frame and receives the first (left) slot. More
    /// than two channels selects TDM.
    pub channels: u8,
    pub directions: Directions,
}

impl Configuration {
    /// Bytes of one frame in memory.
    pub const fn frame_bytes(&self) -> usize {
        self.channels as usize * (self.sample_bits / 8) as usize
    }

    /// Checks the values that no controller can accept.
    pub const fn validate(&self) -> Result<(), Error> {
        let sample_bits_valid = matches!(self.sample_bits, 8 | 16 | 24 | 32);
        if !sample_bits_valid
            || self.slot_bits < self.sample_bits
            || self.slot_bits > 32
            || self.sample_rate == 0
            || self.channels == 0
            || self.channels > 16
            || self.directions.is_empty()
            || !Directions::BOTH.contains(self.directions)
        {
            return Err(Error::InvalidArgument);
        }
        Ok(())
    }
}

impl Default for Configuration {
    /// Philips standard, controller role, 48 kHz, 16-bit stereo, transmit.
    fn default() -> Self {
        Self {
            standard: Standard::Philips,
            role: Role::Controller,
            sample_rate: 48_000,
            sample_bits: 16,
            slot_bits: 16,
            channels: 2,
            directions: Directions::TRANSMIT,
        }
    }
}

/// What a controller supports. `standards` and `roles` have bit
/// `1 << value` set for each supported value. `sample_bits` has bit
/// `sample_bits / 8 - 1` set for each supported sample width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub standards: u8,
    pub roles: u8,
    pub minimum_sample_rate: u32,
    pub maximum_sample_rate: u32,
    pub sample_bits: u8,
    pub maximum_channels: u8,
    pub directions: Directions,
    /// Bytes reserved for the transmit buffer while the stream runs.
    pub transmit_buffer_bytes: u32,
    /// Bytes reserved for the receive buffer while the stream runs.
    pub receive_buffer_bytes: u32,
}

impl Capabilities {
    /// Checks `configuration` against the reported limits. A controller can
    /// still reject a combination that its hardware cannot produce.
    pub const fn check(&self, configuration: &Configuration) -> Result<(), Error> {
        if let Err(error) = configuration.validate() {
            return Err(error);
        }
        let sample_bits = 1 << (configuration.sample_bits / 8 - 1);
        if self.standards & (1 << configuration.standard as u8) == 0
            || self.roles & (1 << configuration.role as u8) == 0
            || configuration.sample_rate < self.minimum_sample_rate
            || configuration.sample_rate > self.maximum_sample_rate
            || self.sample_bits & sample_bits == 0
            || configuration.channels > self.maximum_channels
            || !self.directions.contains(configuration.directions)
        {
            return Err(Error::Unsupported);
        }
        Ok(())
    }
}

/// Stream counters. The counters saturate at `u32::MAX` and restart at zero
/// with each start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// Started directions.
    pub running: Directions,
    /// Times the transmit buffer became empty while transmission ran.
    pub underruns: u32,
    /// Times the receive buffer was full and received samples were lost.
    pub overruns: u32,
}

/// Errors reported by a controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The configuration has a value that no controller accepts.
    InvalidArgument,
    /// The controller cannot produce the configuration.
    Unsupported,
    /// The operation needs a stopped stream.
    Busy,
    /// The direction of the transfer is not running.
    NotStarted,
    /// The controller could not reserve its buffers.
    OutOfMemory,
    /// Any other hardware or driver failure.
    Other,
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::InvalidArgument => "invalid I2S configuration",
            Self::Unsupported => "unsupported I2S configuration",
            Self::Busy => "I2S stream running",
            Self::NotStarted => "I2S direction stopped",
            Self::OutOfMemory => "no memory for I2S buffers",
            Self::Other => "I2S error",
        })
    }
}

impl core::error::Error for Error {}

/// Xila-owned contract for one I2S controller.
pub trait I2sController {
    fn capabilities(&self) -> Capabilities;

    /// Returns the last configuration applied with success.
    fn configuration(&self) -> Configuration;

    /// Applies `configuration` to a stopped stream. Returns [`Error::Busy`]
    /// while a direction runs and keeps the current configuration on error.
    fn configure(&mut self, configuration: Configuration) -> Result<(), Error>;

    /// Reserves the buffers, starts the configured directions and resets the
    /// counters. Transmission begins when writes have queued enough samples
    /// for the first transfer, which can take more than one block (see
    /// [Transfer blocks](crate::i2s#transfer-blocks)). Returns [`Error::Busy`] while
    /// a direction runs.
    fn start(&mut self) -> Result<(), Error>;

    /// Stops both directions, discards queued samples, also accepted samples
    /// that were not sent, and frees the buffers. Stopping a stopped stream
    /// succeeds.
    fn stop(&mut self) -> Result<(), Error>;

    fn status(&self) -> Status;

    /// Bytes that [`Self::write_with`] can accept now. Zero while transmit is
    /// stopped.
    fn writable(&self) -> usize;

    /// Bytes that [`Self::read_with`] can return now. Zero while receive is
    /// stopped.
    fn readable(&self) -> usize;

    /// Lends free transmit buffer space to `fill`, one contiguous region at
    /// a time, in stream order. `fill` writes samples at the start of the
    /// region and returns the bytes written. The controller stops when
    /// `fill` returns less than the region length or when no space is left,
    /// and returns the total. Starts transmission after a start or an
    /// underrun, when enough samples are queued. Returns
    /// [`Error::NotStarted`] while transmit is stopped.
    ///
    /// The buffer size need not be a multiple of the frame size, so a region
    /// can end in the middle of a frame. A producer that writes whole frames
    /// writes the first bytes of the frame at the end of that region, returns
    /// the region length and writes the remaining bytes at the start of the
    /// next region. A producer that returns less stops the transfer, and the
    /// next call offers the same short region again.
    ///
    /// The controller can call `fill` with interrupts masked and with its
    /// state borrowed. `fill` must return quickly and must not call the
    /// controller.
    fn write_with(&mut self, fill: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<usize, Error>;

    /// Lends received samples to `drain`, one contiguous region at a time,
    /// in stream order. `drain` returns the bytes that it consumed. The
    /// controller stops when `drain` returns less than the region length or
    /// when no samples are left, and returns the total. Returns
    /// [`Error::NotStarted`] while receive is stopped.
    ///
    /// A region can end in the middle of a frame, as for
    /// [`Self::write_with`]. `drain` has the same rules as `fill`.
    fn read_with(&mut self, drain: &mut dyn FnMut(&[u8]) -> usize) -> Result<usize, Error>;

    /// Sets a callback for changes that can make a transfer ready: free
    /// transmit space, received samples or a stopped stream. Call it outside
    /// controller locks, also from interrupt handlers or driver tasks.
    fn set_readiness_callback(&mut self, callback: fn());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities() -> Capabilities {
        Capabilities {
            standards: 1 << Standard::Philips as u8,
            roles: 1 << Role::Controller as u8,
            minimum_sample_rate: 8_000,
            maximum_sample_rate: 96_000,
            sample_bits: 0b1010,
            maximum_channels: 2,
            directions: Directions::TRANSMIT,
            transmit_buffer_bytes: 4096,
            receive_buffer_bytes: 0,
        }
    }

    #[test]
    fn default_configuration_is_accepted() {
        assert_eq!(capabilities().check(&Configuration::default()), Ok(()));
        assert_eq!(Configuration::default().frame_bytes(), 4);
    }

    #[test]
    fn malformed_values_are_invalid() {
        for configuration in [
            Configuration {
                sample_bits: 12,
                ..Configuration::default()
            },
            Configuration {
                slot_bits: 8,
                ..Configuration::default()
            },
            Configuration {
                channels: 0,
                ..Configuration::default()
            },
            Configuration {
                directions: Directions(4),
                ..Configuration::default()
            },
        ] {
            assert_eq!(
                capabilities().check(&configuration),
                Err(Error::InvalidArgument)
            );
        }
    }

    #[test]
    fn values_outside_the_capabilities_are_unsupported() {
        for configuration in [
            Configuration {
                standard: Standard::PcmShort,
                ..Configuration::default()
            },
            Configuration {
                role: Role::Target,
                ..Configuration::default()
            },
            Configuration {
                sample_bits: 24,
                slot_bits: 32,
                ..Configuration::default()
            },
            Configuration {
                channels: 4,
                ..Configuration::default()
            },
            Configuration {
                directions: Directions::RECEIVE,
                ..Configuration::default()
            },
            Configuration {
                sample_rate: 192_000,
                ..Configuration::default()
            },
        ] {
            assert_eq!(
                capabilities().check(&configuration),
                Err(Error::Unsupported)
            );
        }
    }
}
