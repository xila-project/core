#![no_std]

pub mod adc;
pub mod audio;
pub mod bluetooth;
pub mod can;
#[cfg(feature = "dac")]
pub mod dac;
pub mod gpio;
pub mod hash;
pub mod human_interface;
pub mod i2c;
#[cfg(feature = "i2s")]
pub mod i2s;
pub mod kind;
pub mod mqtt;
pub mod neural_network;
pub mod one_wire;
pub mod power;
pub mod pwm;
pub mod real_time_clock;
pub mod screen;
pub mod spi;
pub mod uart;
#[cfg(feature = "usb-device")]
pub mod usb_device;
pub mod watchdog;
pub mod wifi;
