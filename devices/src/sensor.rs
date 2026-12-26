//! Sensor nodes under `/devices/sensors/<name>`.
//!
//! Query each quantity with [`GET_CAPABILITIES`]. [`SELECT_QUANTITY`] also
//! selects it for subsequent reads on this opening. Both commands require
//! read access only. Selection does not configure the hardware.
//! A bad version or nonzero reserved field returns `InvalidArgument`. An
//! unknown or absent quantity returns `Unsupported`. New quantities and units
//! do not change [`ABI_VERSION`].
//!
//! | Quantity                | Unit                     | Values  | Exponent |
//! |-------------------------|--------------------------|---------|----------|
//! | [`TEMPERATURE`]         | Degree Celsius           | 1       | -3       |
//! | [`RELATIVE_HUMIDITY`]   | Percent                  | 1       | -3       |
//! | [`PRESSURE`]            | Pascal                   | 1       | -3       |
//! | [`ACCELERATION`]        | Metre per second squared | X, Y, Z | -6       |
//! | [`ANGULAR_VELOCITY`]    | Radian per second        | X, Y, Z | -6       |
//!
//! A read returns one [`READING_SIZE`]-byte record in little-endian order.
//! Bytes 0..2 hold the version, byte 2 the quantity and byte 3 the signed
//! decimal exponent. Bytes 4..16 hold three signed 32-bit values. A value in
//! the unit of the quantity is `value * 10^exponent`. Use the exponent of the
//! record. The three values of a motion quantity come from one conversion. A
//! scalar quantity uses the first value and the other two are zero. Bytes
//! 16..24 hold the unsigned 64-bit acquisition time in monotonic microseconds
//! since boot.
//!
//! A read does not wait. It returns `WouldBlock` when the sensor has no result,
//! and starts a conversion if none runs. The next successful read returns the
//! result of that conversion. `poll` reports the node as readable when a read
//! does not return `WouldBlock` or when a read can start a conversion. A
//! sensor that cannot report the end of a conversion is always readable for
//! `poll`. Sleep after `WouldBlock` before the next read.

use file_system::define_command;

pub const ABI_VERSION: u16 = 1;
pub const READING_SIZE: usize = 24;

pub const TEMPERATURE: u8 = 1;
pub const RELATIVE_HUMIDITY: u8 = 2;
pub const PRESSURE: u8 = 3;
pub const ACCELERATION: u8 = 4;
pub const ANGULAR_VELOCITY: u8 = 5;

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
        /// Decimal exponent of the values in a reading.
        pub exponent: i8,
        pub reserved: [u8; 3],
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

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};
    use file_system::{ControlCommand, ControlDirectionFlags};

    #[test]
    fn payloads_have_the_specified_layout() {
        assert_eq!(READING_SIZE, 24);
        assert_eq!(size_of::<QuantityAbi>(), 4);
        assert_eq!(offset_of!(QuantityAbi, version), 0);
        assert_eq!(offset_of!(QuantityAbi, quantity), 2);
        assert_eq!(offset_of!(QuantityAbi, reserved), 3);
        assert_eq!(size_of::<CapabilitiesAbi>(), 16);
        assert_eq!(offset_of!(CapabilitiesAbi, version), 0);
        assert_eq!(offset_of!(CapabilitiesAbi, quantity), 2);
        assert_eq!(offset_of!(CapabilitiesAbi, unit), 3);
        assert_eq!(offset_of!(CapabilitiesAbi, exponent), 4);
        assert_eq!(offset_of!(CapabilitiesAbi, reserved), 5);
        assert_eq!(offset_of!(CapabilitiesAbi, minimum_rate_millihertz), 8);
        assert_eq!(offset_of!(CapabilitiesAbi, maximum_rate_millihertz), 12);
    }

    #[test]
    fn numbers_are_fixed() {
        assert_eq!(ABI_VERSION, 1);
        let quantities = [
            TEMPERATURE,
            RELATIVE_HUMIDITY,
            PRESSURE,
            ACCELERATION,
            ANGULAR_VELOCITY,
        ];
        assert_eq!(quantities, [1, 2, 3, 4, 5]);
        let units = [
            DEGREE_CELSIUS,
            PERCENT,
            PASCAL,
            METRE_PER_SECOND_SQUARED,
            RADIAN_PER_SECOND,
        ];
        assert_eq!(units, [1, 2, 3, 4, 5]);
        let commands = [GET_CAPABILITIES::IDENTIFIER, SELECT_QUANTITY::IDENTIFIER];
        for (number, command) in commands.into_iter().enumerate() {
            assert_eq!(command.get_kind(), b'S');
            assert_eq!(usize::from(command.get_number()), number);
            assert_eq!(command.get_direction(), ControlDirectionFlags::Read);
        }
    }
}
