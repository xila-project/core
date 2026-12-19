//! DAC output device contract (`/devices/dac/<name>`).
//!
//! Each node controls one output channel. A plain write sets its raw output
//! code as a little-endian `u16`. The code must fit the resolution reported by
//! [`GET_INFO`]. Reads are unsupported.
//!
//! # Control commands (kind `b'd'`)
//!
//! | Number | Command | Direction | Input | Output | Effect |
//! |---|---|---|---|---|---|
//! | `0x00` | `GET_INFO` | Read | `VersionAbi` | `InfoAbi` | Returns the output resolution. |
//! | `0x01` | `DISABLE` | Write | `VersionAbi` | `VersionAbi` | Disables the output channel: the pad stops driving a voltage and returns to high impedance. A later plain write re-enables the channel. |
//!
//! Every structure starts with [`ABI_VERSION`]. Reserved fields must be zero.
//! A wrong version, non-zero reserved field, or output code above full scale is
//! `InvalidArgument`.

use file_system::define_command;

/// Version of every DAC control ABI structure in this module.
pub const ABI_VERSION: u16 = 1;

shared::plain_data! {
    #[repr(C)]
    /// Carries the ABI version and a reserved field.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct VersionAbi {
        pub version: u16,
        pub reserved: u16,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Output resolution in bits.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct InfoAbi {
        pub version: u16,
        pub resolution_bits: u8,
        pub reserved: u8,
    }
}

define_command!(GET_INFO, Read, crate::kind::DAC, 0x00, VersionAbi, InfoAbi);
define_command!(
    DISABLE,
    Write,
    crate::kind::DAC,
    0x01,
    VersionAbi,
    VersionAbi
);
