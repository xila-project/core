//! Audio character-device control contract (`device::kind::AUDIO`).
//!
//! Configuration is fixed for an open stream. [`GET_WRITABLE`] returns free
//! bytes. Volume is `0..=100` percent, applied when rendering. [`STOP`] pauses
//! on the next callback and retains queued PCM.
//! [`GET_UNDERRUNS`] returns the number of output underruns since boot.
//! The count saturates at `u32::MAX`.

use file_system::define_command;
use io_error::{Kind, Result};

use crate::kind;

/// The little-endian representation of one PCM sample in the device byte stream.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    /// Unsigned 8-bit, with silence at 128.
    U8 = 0,
    I16 = 1,
    I24 = 2,
    I32 = 3,
    /// IEEE 754, with full scale at -1.0 and 1.0.
    F32 = 4,
}

impl SampleFormat {
    pub const fn sample_size(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::I16 => 2,
            Self::I24 => 3,
            Self::I32 | Self::F32 => 4,
        }
    }
}

impl TryFrom<u8> for SampleFormat {
    type Error = Kind;

    fn try_from(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::U8),
            1 => Ok(Self::I16),
            2 => Ok(Self::I24),
            3 => Ok(Self::I32),
            4 => Ok(Self::F32),
            _ => Err(Kind::InvalidArgument),
        }
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Fixed-width device payload. Frames contain one sample per interleaved channel.
    ///
    /// The format is stored as a byte so malformed command data cannot create an
    /// invalid Rust enum. Reserved bytes must be zero; there is no implicit padding.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Configuration {
        pub sample_rate: u32,
        pub channels: u8,
        format: u8,
        reserved: [u8; 2],
    }
}

impl Configuration {
    pub const fn new(sample_rate: u32, channels: u8, format: SampleFormat) -> Self {
        Self {
            sample_rate,
            channels,
            format: format as u8,
            reserved: [0; 2],
        }
    }

    pub fn sample_format(&self) -> Result<SampleFormat> {
        SampleFormat::try_from(self.format)
    }

    pub fn validate(&self) -> Result<()> {
        if self.sample_rate == 0 || !(1..=8).contains(&self.channels) || self.reserved != [0; 2] {
            return Err(Kind::InvalidArgument);
        }
        self.sample_format()?;
        Ok(())
    }

    pub fn frame_size(&self) -> Result<usize> {
        self.validate()?;
        Ok(self.channels as usize * self.sample_format()?.sample_size())
    }
}

define_command!(
    SET_CONFIGURATION,
    Write,
    kind::AUDIO,
    0x01,
    Configuration,
    ()
);
define_command!(
    GET_CONFIGURATION,
    Read,
    kind::AUDIO,
    0x02,
    (),
    Configuration
);
define_command!(GET_WRITABLE, Read, kind::AUDIO, 0x03, (), u32);
define_command!(SET_VOLUME, Write, kind::AUDIO, 0x04, u8, ());
define_command!(GET_VOLUME, Read, kind::AUDIO, 0x05, (), u8);
define_command!(START, Write, kind::AUDIO, 0x06, (), ());
define_command!(STOP, Write, kind::AUDIO, 0x07, (), ());
define_command!(GET_UNDERRUNS, Read, kind::AUDIO, 0x08, (), u32);

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::offset_of;
    use file_system::ControlCommand;

    #[test]
    fn sample_formats_keep_their_values() {
        assert_eq!(SampleFormat::U8 as u8, 0);
        assert_eq!(SampleFormat::I16 as u8, 1);
        assert_eq!(SampleFormat::I24 as u8, 2);
        assert_eq!(SampleFormat::I32 as u8, 3);
        assert_eq!(SampleFormat::F32 as u8, 4);
    }

    #[test]
    fn configuration_keeps_its_layout() {
        assert_eq!(size_of::<Configuration>(), 8);
        assert_eq!(offset_of!(Configuration, sample_rate), 0);
        assert_eq!(offset_of!(Configuration, channels), 4);
        assert_eq!(offset_of!(Configuration, format), 5);
        assert_eq!(offset_of!(Configuration, reserved), 6);
    }

    /// An identifier holds the direction (bit 30 for a read, bit 31 for a
    /// write), the size of the payload, the kind of the device and the number.
    #[test]
    fn commands_keep_their_identifiers() {
        assert_eq!(SET_CONFIGURATION::IDENTIFIER.raw(), 0x8008_4101);
        assert_eq!(GET_CONFIGURATION::IDENTIFIER.raw(), 0x4008_4102);
        assert_eq!(GET_WRITABLE::IDENTIFIER.raw(), 0x4004_4103);
        assert_eq!(SET_VOLUME::IDENTIFIER.raw(), 0x8001_4104);
        assert_eq!(GET_VOLUME::IDENTIFIER.raw(), 0x4001_4105);
        assert_eq!(START::IDENTIFIER.raw(), 0x8000_4106);
        assert_eq!(STOP::IDENTIFIER.raw(), 0x8000_4107);
        assert_eq!(GET_UNDERRUNS::IDENTIFIER.raw(), 0x4004_4108);
    }
}
