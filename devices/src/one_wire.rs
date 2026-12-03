//! 1-Wire bus controls for `/devices/one_wire/<name>`.
//!
//! Use [`SELECT_ROM`] or [`SKIP_ROM`] before a plain read or write. Both
//! commands reset the bus. [`RESET`] and [`SEARCH`] clear the selection.
//! A new opening starts with no selection. All commands require write access.
//! Set `version` to [`ABI_VERSION`] and set all reserved fields to zero.

use file_system::{ControlDirectionFlags, define_command};

pub const ABI_VERSION: u16 = 1;
pub const MAX_SEARCH_RESULTS: usize = 8;
/// Maximum bytes transferred per plain read or write.
pub const MAX_TRANSFER_BYTES: usize = 32;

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
    pub struct ResetAbi {
        pub version: u16,
        /// One if a device sent a presence pulse. Zero otherwise.
        pub presence: u8,
        pub reserved: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SearchInputAbi {
        pub version: u16,
        /// Zero for all devices. One for devices with an alarm.
        pub alarm_only: u8,
        /// Maximum ROM codes to return, from one to [`MAX_SEARCH_RESULTS`].
        pub capacity: u8,
        /// Zero starts a new search. One continues the previous search in
        /// the same mode if [`SearchOutputAbi::more`] was one.
        pub continuation: u8,
        pub reserved: [u8; 3],
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SearchOutputAbi {
        pub version: u16,
        pub count: u8,
        /// One if a branch remains to search. Zero otherwise.
        pub more: u8,
        /// ROM codes in wire order. Entries after `count` are zero.
        pub roms: [[u8; 8]; MAX_SEARCH_RESULTS],
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct SelectRomAbi {
        pub version: u16,
        pub reserved: u16,
        /// Family byte, six serial number bytes, then CRC8.
        pub rom: [u8; 8],
    }
}

define_command!(
    RESET,
    ControlDirectionFlags::all(),
    crate::kind::ONE_WIRE,
    0,
    VersionAbi,
    ResetAbi
);
define_command!(
    SEARCH,
    ControlDirectionFlags::all(),
    crate::kind::ONE_WIRE,
    1,
    SearchInputAbi,
    SearchOutputAbi
);
define_command!(
    SELECT_ROM,
    Write,
    crate::kind::ONE_WIRE,
    2,
    SelectRomAbi,
    VersionAbi
);
define_command!(
    SKIP_ROM,
    Write,
    crate::kind::ONE_WIRE,
    3,
    VersionAbi,
    VersionAbi
);
