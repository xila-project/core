//! Sensor nodes under `/devices/sensors/<name>`.
//!
//! Query each quantity with [`GET_CAPABILITIES`]. [`SELECT_QUANTITY`] also
//! selects it for subsequent reads on this opening. Both commands require
//! read access only. Selection does not configure the hardware.
//! An unknown identifier, bad version or nonzero reserved field returns
//! `InvalidArgument`. An absent quantity returns `Unsupported`.
//!
//! A read returns one [`READING_SIZE`]-byte record in little-endian order.
//! Bytes 0..2 hold the version, byte 2 the quantity and byte 3 zero.
//! Bytes 4..8 hold the signed 32-bit value. Divide by [`SCALE`] for the
//! reported unit. Bytes 8..16 hold the unsigned 64-bit acquisition time
//! in monotonic microseconds since boot.

use file_system::define_command;

pub const ABI_VERSION: u16 = 1;
pub const READING_SIZE: usize = 16;
pub const SCALE: u16 = 1000;

pub const TEMPERATURE: u8 = 1;
pub const RELATIVE_HUMIDITY: u8 = 2;
pub const PRESSURE: u8 = 3;
pub const ACCELERATION_X: u8 = 4;
pub const ACCELERATION_Y: u8 = 5;
pub const ACCELERATION_Z: u8 = 6;
pub const ANGULAR_VELOCITY_X: u8 = 7;
pub const ANGULAR_VELOCITY_Y: u8 = 8;
pub const ANGULAR_VELOCITY_Z: u8 = 9;

pub const DEGREE_CELSIUS: u8 = 1;
pub const PERCENT: u8 = 2;
pub const PASCAL: u8 = 3;
pub const METRE_PER_SECOND_SQUARED: u8 = 4;
pub const RADIAN_PER_SECOND: u8 = 5;

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct QuantityAbi {
        pub version: u16,
        pub quantity: u8,
        pub reserved: u8,
    }
}

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct CapabilitiesAbi {
        pub version: u16,
        pub quantity: u8,
        pub unit: u8,
        pub scale: u16,
        pub reserved: u16,
        /// Zero permits sampling on demand.
        pub minimum_rate_millihertz: u32,
        pub maximum_rate_millihertz: u32,
    }
}

define_command!(
    GET_CAPABILITIES,
    Read,
    crate::kind::SENSOR,
    0,
    QuantityAbi,
    CapabilitiesAbi
);
define_command!(
    SELECT_QUANTITY,
    Read,
    crate::kind::SENSOR,
    1,
    QuantityAbi,
    CapabilitiesAbi
);
