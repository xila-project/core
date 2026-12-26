//! Addressable LED strip nodes under `/devices/led/<name>`.
//!
//! [`GET_INFO`] returns the fixed strip configuration and active brightness.
//! [`SET_BRIGHTNESS`] updates the brightness (`0..=255`) for subsequent writes.
//! Plain writes send packed logical bytes for the complete strip (`[R, G, B]`
//! or `[R, G, B, W]`); any other length returns `InvalidArgument` and changes
//! nothing. Reads return `Unsupported`. LEDs keep their last frame after close.

use file_system::define_command;

pub const ABI_VERSION: u16 = 1;
/// Safe default on a 500 mA USB 2.0 port (`60 * (1 + 60 * 16 / 255) = 286 mA`).
pub const DEFAULT_BRIGHTNESS: u8 = 16;

pub const CHIP_WS2812: u8 = 1;
pub const CHIP_SK6812_RGB: u8 = 2;
pub const CHIP_SK6812_RGBW: u8 = 3;

pub const COLOR_ORDER_RGB: u8 = 1;
pub const COLOR_ORDER_GRB: u8 = 2;
pub const COLOR_ORDER_BGR: u8 = 3;
pub const COLOR_ORDER_RGBW: u8 = 4;
pub const COLOR_ORDER_GRBW: u8 = 5;

shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct VersionAbi { pub version: u16, pub reserved: u16 }
}
shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct InfoAbi {
        pub version: u16,
        pub led_count: u16,
        pub chip_type: u8,
        pub color_order: u8,
        pub brightness: u8,
        pub bytes_per_led: u8,
    }
}
shared::plain_data! {
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct BrightnessAbi { pub version: u16, pub brightness: u8, pub reserved: u8 }
}

define_command!(
    GET_INFO,
    Read,
    crate::kind::LED_STRIP,
    0,
    VersionAbi,
    InfoAbi
);
define_command!(
    SET_BRIGHTNESS,
    Write,
    crate::kind::LED_STRIP,
    1,
    BrightnessAbi,
    InfoAbi
);

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};
    use file_system::{ControlCommand, ControlDirectionFlags};

    #[test]
    fn payloads_and_numbers_are_fixed() {
        assert_eq!(size_of::<VersionAbi>(), 4);
        assert_eq!(offset_of!(VersionAbi, reserved), 2);
        assert_eq!(size_of::<BrightnessAbi>(), 4);
        assert_eq!(offset_of!(BrightnessAbi, brightness), 2);
        assert_eq!(offset_of!(BrightnessAbi, reserved), 3);
        assert_eq!(size_of::<InfoAbi>(), 8);
        assert_eq!(offset_of!(InfoAbi, led_count), 2);
        assert_eq!(offset_of!(InfoAbi, chip_type), 4);
        assert_eq!(offset_of!(InfoAbi, color_order), 5);
        assert_eq!(offset_of!(InfoAbi, brightness), 6);
        assert_eq!(offset_of!(InfoAbi, bytes_per_led), 7);
        assert_eq!(ABI_VERSION, 1);
        assert_eq!(DEFAULT_BRIGHTNESS, 16);
        assert_eq!([CHIP_WS2812, CHIP_SK6812_RGB, CHIP_SK6812_RGBW], [1, 2, 3]);
        let orders = [COLOR_ORDER_RGB, COLOR_ORDER_GRB, COLOR_ORDER_BGR];
        assert_eq!(orders, [1, 2, 3]);
        assert_eq!([COLOR_ORDER_RGBW, COLOR_ORDER_GRBW], [4, 5]);
        let get = GET_INFO::IDENTIFIER;
        let set = SET_BRIGHTNESS::IDENTIFIER;
        assert_eq!(get.get_kind(), b'R');
        assert_eq!(get.get_number(), 0);
        assert_eq!(get.get_direction(), ControlDirectionFlags::Read);
        assert_eq!(set.get_kind(), b'R');
        assert_eq!(set.get_number(), 1);
        assert_eq!(set.get_direction(), ControlDirectionFlags::Write);
    }
}
