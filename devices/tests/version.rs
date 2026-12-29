//! The version messages of the classes keep their layout: two 16-bit fields, or one 32-bit
//! field for the UART.
#![cfg(all(feature = "dac", feature = "i2s", feature = "led-strip"))]

use shared::{AnyByLayout, PlainData};

/// The size, the alignment and the bytes of a message.
fn layout<T: PlainData>(mut message: T) -> (usize, usize, Vec<u8>) {
    let bytes = AnyByLayout::from_mutable(&mut message).as_mutable_bytes();
    (size_of::<T>(), align_of::<T>(), bytes.to_vec())
}

#[test]
fn version_messages_keep_their_bytes() {
    macro_rules! check {
        ($($class:ident),*) => {$(
            let message = device::$class::VersionAbi { version: 0x0201, reserved: 0x0403 };
            assert_eq!(layout(message), (4, 2, vec![1, 2, 3, 4]), stringify!($class));
            assert_eq!(device::$class::ABI_VERSION, 1);
        )*};
    }
    check!(
        adc,
        can,
        dac,
        gpio,
        human_interface,
        i2s,
        led_strip,
        one_wire,
        pwm
    );
    let message = device::uart::VersionAbi {
        version: 0x0403_0201,
    };
    assert_eq!(layout(message), (4, 4, vec![1, 2, 3, 4]));
}
