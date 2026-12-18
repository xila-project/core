//! Inter-IC Sound (I2S) device ABI for `/devices/i2s/<name>`.
//!
//! An I2S node streams raw PCM samples to and from one I2S controller. Writes
//! queue samples for transmission and reads return received samples. The byte
//! stream holds interleaved frames: one sample for each channel, in slot
//! order. A sample is a little-endian integer of `sample_bits / 8` bytes, so a
//! 24-bit sample takes 3 bytes. Reads and writes transfer whole frames only:
//! the node rounds the count down to a multiple of the frame size, and returns
//! `InvalidArgument` for a buffer shorter than one frame.
//!
//! Transfers do not wait. A write that finds no space and a read that finds no
//! samples return `WouldBlock`; poll the node to wait. A write or a read while
//! its direction is stopped returns `InvalidState`.
//!
//! [`START`] reserves the buffers and starts the configured directions.
//! Transmission begins when writes have queued enough samples for the first
//! transfer. A controller can send in blocks of a fixed size, for example one
//! DMA descriptor, and wait for more than one full block. When the transmit
//! buffer becomes empty, the controller sends no more samples and counts one
//! underrun. It can discard samples of a partly filled block at that moment.
//! The next writes start transmission again. When the application does not
//! read in time, the controller discards received samples and counts one
//! overrun. [`STOP`] stops both directions, discards queued samples, also
//! accepted samples that were not sent, and frees the buffers.
//!
//! `flush` returns at once and does not send queued samples. No command
//! waits until they are sent (core#1295). To get the last samples on the
//! wire, write whole frames of silence after them, at least
//! `transmit_buffer_bytes` bytes in total (rounded up to whole frames): the
//! last samples are then in full blocks, which the controller sends before it
//! can underrun.
//!
//! # Control commands (kind `b'I'`)
//!
//! | Number | Command             | Direction | Input              | Output             |
//! |--------|---------------------|-----------|--------------------|--------------------|
//! | `0x00` | `GET_CAPABILITIES`  | Read      | `VersionAbi`       | `CapabilitiesAbi`  |
//! | `0x01` | `GET_CONFIGURATION` | Read      | `VersionAbi`       | `ConfigurationAbi` |
//! | `0x02` | `SET_CONFIGURATION` | Write     | `ConfigurationAbi` | `VersionAbi`       |
//! | `0x03` | `START`             | Write     | `VersionAbi`       | `VersionAbi`       |
//! | `0x04` | `STOP`              | Write     | `VersionAbi`       | `VersionAbi`       |
//! | `0x05` | `GET_STATUS`        | Read      | `VersionAbi`       | `StatusAbi`        |
//!
//! Every structure starts with a `version` field equal to [`ABI_VERSION`], and
//! its reserved fields must be zero. Otherwise the command returns
//! `InvalidArgument`. [`SET_CONFIGURATION`] while a direction runs returns
//! `ResourceBusy`. A configuration outside the capabilities returns
//! `Unsupported`.

use file_system::define_command;

use crate::kind;

/// Version of every I2S control ABI structure in this module.
pub const ABI_VERSION: u16 = 1;

/// Philips standard: word select changes one bit clock before the first data bit.
pub const STANDARD_PHILIPS: u8 = 0;
/// Left-justified (MSB) standard: word select changes with the first data bit.
pub const STANDARD_LEFT_JUSTIFIED: u8 = 1;
/// PCM short frame (DSP mode A): a one-bit word select pulse before the first slot.
pub const STANDARD_PCM_SHORT: u8 = 2;
/// PCM long frame (DSP mode B): word select stays active for the first slot.
pub const STANDARD_PCM_LONG: u8 = 3;

/// The node drives the bit clock and the word select signal.
pub const ROLE_CONTROLLER: u8 = 0;
/// The other device drives the bit clock and the word select signal.
pub const ROLE_TARGET: u8 = 1;

/// The node sends samples (data output line).
pub const DIRECTION_TRANSMIT: u8 = 1 << 0;
/// The node receives samples (data input line).
pub const DIRECTION_RECEIVE: u8 = 1 << 1;

shared::plain_data! {
    #[repr(C)]
    /// Carries only the ABI version. Input of queries and output of commands
    /// that have no other payload.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct VersionAbi {
        pub version: u16,
        pub reserved: u16,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Stream format and role.
    ///
    /// - `standard`: one of the `STANDARD_*` values.
    /// - `role`: [`ROLE_CONTROLLER`] or [`ROLE_TARGET`].
    /// - `sample_rate`: frames each second.
    /// - `sample_bits`: 8, 16, 24 or 32 bits of sample data.
    /// - `slot_bits`: bit clocks for each slot on the wire, at least
    ///   `sample_bits`. Zero selects `sample_bits`.
    /// - `channels`: slots in each frame, 1 to 16. One channel sends the same
    ///   sample in both slots of a stereo frame and receives the first (left)
    ///   slot. More than two channels selects time-division multiplexing
    ///   (TDM).
    /// - `directions`: a combination of `DIRECTION_*` bits, not zero.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ConfigurationAbi {
        pub version: u16,
        pub standard: u8,
        pub role: u8,
        pub sample_rate: u32,
        pub sample_bits: u8,
        pub slot_bits: u8,
        pub channels: u8,
        pub directions: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// What the controller supports.
    ///
    /// `standards` has bit `1 << STANDARD_*` set for each supported standard,
    /// `roles` has bit `1 << ROLE_*` set for each supported role, and
    /// `sample_bits` has bit 0, 1, 2 or 3 set when 8, 16, 24 or 32-bit
    /// samples are supported. The buffer sizes are the bytes that the node
    /// reserves for each direction while it runs.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct CapabilitiesAbi {
        pub version: u16,
        pub standards: u8,
        pub roles: u8,
        pub minimum_sample_rate: u32,
        pub maximum_sample_rate: u32,
        pub sample_bits: u8,
        pub maximum_channels: u8,
        pub directions: u8,
        pub reserved: u8,
        pub transmit_buffer_bytes: u32,
        pub receive_buffer_bytes: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Stream state. `running` holds the `DIRECTION_*` bits of the started
    /// directions. The counters saturate at `u32::MAX` and restart at zero
    /// with each [`START`]. `writable` and `readable` are the bytes that a
    /// write or a read can transfer now.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct StatusAbi {
        pub version: u16,
        pub running: u8,
        pub reserved: u8,
        pub underruns: u32,
        pub overruns: u32,
        pub writable: u32,
        pub readable: u32,
    }
}

define_command!(
    GET_CAPABILITIES,
    Read,
    kind::I2S,
    0x00,
    VersionAbi,
    CapabilitiesAbi
);
define_command!(
    GET_CONFIGURATION,
    Read,
    kind::I2S,
    0x01,
    VersionAbi,
    ConfigurationAbi
);
define_command!(
    SET_CONFIGURATION,
    Write,
    kind::I2S,
    0x02,
    ConfigurationAbi,
    VersionAbi
);
define_command!(START, Write, kind::I2S, 0x03, VersionAbi, VersionAbi);
define_command!(STOP, Write, kind::I2S, 0x04, VersionAbi, VersionAbi);
define_command!(GET_STATUS, Read, kind::I2S, 0x05, VersionAbi, StatusAbi);
