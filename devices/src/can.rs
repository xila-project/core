//! Controller Area Network device ABI for `/devices/can/<name>`.
//!
//! Read and write each transfer one frame. A write requires exactly
//! [`FRAME_SIZE`] bytes. A read requires at least that much space.
//! A non-ready operation returns `WouldBlock`. A receive overrun returns
//! `NoBuffers`. While the controller is bus off, transfers return
//! `DeviceUnavailable`.
//!
//! Control commands use kind `b'c'`. All command inputs carry version 1.
//! Set reserved fields to zero. [`SET_FILTERS`] replaces the active list
//! and reports where the new list runs. [`RECOVER_BUS_OFF`] requests
//! recovery. Use [`GET_BUS_STATUS`] to check when recovery completes.

use file_system::define_command;

pub const ABI_VERSION: u16 = 1;
pub const FRAME_SIZE: usize = 76;
/// Maximum filters per version 1 request. The controller can impose a lower limit.
pub const MAXIMUM_FILTERS: usize = 16;

pub const FRAME_EXTENDED: u16 = 1 << 0;
pub const FRAME_REMOTE: u16 = 1 << 1;
pub const FRAME_FD: u16 = 1 << 2;
pub const FRAME_BIT_RATE_SWITCH: u16 = 1 << 3;
pub const FRAME_ERROR_STATE_INDICATOR: u16 = 1 << 4;
pub const FRAME_FLAGS: u16 =
    FRAME_EXTENDED | FRAME_REMOTE | FRAME_FD | FRAME_BIT_RATE_SWITCH | FRAME_ERROR_STATE_INDICATOR;

pub const MODE_NORMAL: u8 = 0;
pub const MODE_LISTEN_ONLY: u8 = 1;
pub const MODE_LOOPBACK: u8 = 2;
pub const MODE_NORMAL_SUPPORTED: u8 = 1 << MODE_NORMAL;
pub const MODE_LISTEN_ONLY_SUPPORTED: u8 = 1 << MODE_LISTEN_ONLY;
pub const MODE_LOOPBACK_SUPPORTED: u8 = 1 << MODE_LOOPBACK;

pub const FILTER_UNFILTERED: u8 = 0;
pub const FILTER_HARDWARE: u8 = 1;
pub const FILTER_SOFTWARE_FALLBACK: u8 = 2;

pub const STATE_ERROR_ACTIVE: u8 = 0;
pub const STATE_ERROR_PASSIVE: u8 = 1;
pub const STATE_BUS_OFF: u8 = 2;

shared::plain_data! {
    #[repr(C)]
    /// Version 1 frame. The byte stream uses little-endian integers.
    ///
    /// Bytes 0 to 1 carry the version, 2 to 3 the flags, and 4 to 7 the
    /// identifier. Byte 8 is the length, bytes 9 to 11 are reserved, and
    /// bytes 12 to 75 carry the data. A remote frame uses the requested
    /// classic length and carries no data. CAN FD supports data lengths
    /// 0 to 8, 12, 16, 20, 24, 32, 48 and 64.
    /// Reads zero unused data bytes. Writes ignore unused data bytes.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct FrameAbi {
        pub version: u16,
        pub flags: u16,
        pub identifier: u32,
        pub length: u8,
        pub reserved: [u8; 3],
        pub data: [u8; 64],
    }
}

impl FrameAbi {
    pub fn from_bytes(bytes: &[u8; FRAME_SIZE]) -> Self {
        let &[
            version_low,
            version_high,
            flags_low,
            flags_high,
            identifier0,
            identifier1,
            identifier2,
            identifier3,
            length,
            reserved0,
            reserved1,
            reserved2,
            ref data @ ..,
        ] = bytes;
        Self {
            version: u16::from_le_bytes([version_low, version_high]),
            flags: u16::from_le_bytes([flags_low, flags_high]),
            identifier: u32::from_le_bytes([identifier0, identifier1, identifier2, identifier3]),
            length,
            reserved: [reserved0, reserved1, reserved2],
            data: *data,
        }
    }

    pub fn write_bytes(&self, bytes: &mut [u8; FRAME_SIZE]) {
        bytes[..2].copy_from_slice(&self.version.to_le_bytes());
        bytes[2..4].copy_from_slice(&self.flags.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.identifier.to_le_bytes());
        bytes[8] = self.length;
        bytes[9..12].copy_from_slice(&self.reserved);
        bytes[12..].copy_from_slice(&self.data);
    }
}

const _: () = assert!(size_of::<FrameAbi>() == FRAME_SIZE);

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct VersionAbi {
        pub version: u16,
        pub reserved: u16,
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct CapabilitiesAbi {
        pub version: u16,
        pub classic: u8,
        pub fd: u8,
        pub maximum_nominal_bit_rate: u32,
        /// Zero when the controller has no CAN FD data bit rate.
        pub maximum_data_bit_rate: u32,
        pub hardware_filters: u16,
        /// Maximum total filters with software fallback, or zero when unavailable.
        pub software_filter_limit: u16,
        pub modes: u8,
        /// One if the hardware can exclude frames of the other identifier format.
        pub hardware_filter_distinguishes_formats: u8,
        pub reserved: [u8; 2],
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ConfigurationAbi {
        pub version: u16,
        pub mode: u8,
        pub reserved: u8,
        pub nominal_bit_rate: u32,
        /// Zero selects classic CAN.
        pub data_bit_rate: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ModeAbi {
        pub version: u16,
        pub mode: u8,
        pub reserved: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FilterAbi {
        pub identifier: u32,
        /// A set bit compares the corresponding identifier bit.
        pub mask: u32,
        /// Zero for standard identifiers, one for extended identifiers.
        pub extended: u8,
        pub reserved: [u8; 3],
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FiltersAbi {
        pub version: u16,
        /// Number of active entries. Zero accepts all frames.
        pub count: u8,
        pub reserved: u8,
        pub filters: [FilterAbi; MAXIMUM_FILTERS],
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct FilteringAbi {
        pub version: u16,
        pub filtering: u8,
        pub reserved: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct BusStatusAbi {
        pub version: u16,
        pub state: u8,
        pub reserved: u8,
        pub transmit_error_count: u16,
        pub receive_error_count: u16,
    }
}

define_command!(
    GET_CAPABILITIES,
    Read,
    crate::kind::CAN,
    0,
    VersionAbi,
    CapabilitiesAbi
);
define_command!(
    GET_CONFIGURATION,
    Read,
    crate::kind::CAN,
    1,
    VersionAbi,
    ConfigurationAbi
);
define_command!(
    SET_CONFIGURATION,
    Write,
    crate::kind::CAN,
    2,
    ConfigurationAbi,
    VersionAbi
);
define_command!(SET_MODE, Write, crate::kind::CAN, 3, ModeAbi, VersionAbi);
define_command!(
    SET_FILTERS,
    Write,
    crate::kind::CAN,
    4,
    FiltersAbi,
    FilteringAbi
);
define_command!(
    GET_BUS_STATUS,
    Read,
    crate::kind::CAN,
    5,
    VersionAbi,
    BusStatusAbi
);
define_command!(
    RECOVER_BUS_OFF,
    Write,
    crate::kind::CAN,
    6,
    VersionAbi,
    VersionAbi
);

#[cfg(test)]
mod tests {
    use core::mem::offset_of;

    use file_system::{ControlCommand, ControlDirectionFlags};

    use super::{
        FRAME_SIZE, FrameAbi, GET_BUS_STATUS, GET_CAPABILITIES, GET_CONFIGURATION, RECOVER_BUS_OFF,
        SET_CONFIGURATION, SET_FILTERS, SET_MODE,
    };

    #[test]
    fn frame_offsets_are_fixed() {
        assert_eq!(size_of::<FrameAbi>(), FRAME_SIZE);
        assert_eq!(offset_of!(FrameAbi, version), 0);
        assert_eq!(offset_of!(FrameAbi, flags), 2);
        assert_eq!(offset_of!(FrameAbi, identifier), 4);
        assert_eq!(offset_of!(FrameAbi, length), 8);
        assert_eq!(offset_of!(FrameAbi, reserved), 9);
        assert_eq!(offset_of!(FrameAbi, data), 12);
    }

    #[test]
    fn control_identifiers_and_directions_are_fixed() {
        let commands = [
            (GET_CAPABILITIES::IDENTIFIER, ControlDirectionFlags::Read),
            (GET_CONFIGURATION::IDENTIFIER, ControlDirectionFlags::Read),
            (SET_CONFIGURATION::IDENTIFIER, ControlDirectionFlags::Write),
            (SET_MODE::IDENTIFIER, ControlDirectionFlags::Write),
            (SET_FILTERS::IDENTIFIER, ControlDirectionFlags::Write),
            (GET_BUS_STATUS::IDENTIFIER, ControlDirectionFlags::Read),
            (RECOVER_BUS_OFF::IDENTIFIER, ControlDirectionFlags::Write),
        ];
        for (number, (command, direction)) in commands.into_iter().enumerate() {
            assert_eq!(command.get_kind(), b'c');
            assert_eq!(usize::from(command.get_number()), number);
            assert_eq!(command.get_direction(), direction);
        }
    }
}
