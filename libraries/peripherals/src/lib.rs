#![no_std]

#[cfg(feature = "adc")]
pub mod adc;

#[cfg(feature = "can")]
pub mod can;

#[cfg(feature = "dac")]
pub mod dac;

#[cfg(feature = "gpio")]
pub mod gpio;

#[cfg(feature = "human-interface")]
pub mod human_interface;

#[cfg(feature = "i2c")]
pub mod i2c;

#[cfg(feature = "i2s")]
pub mod i2s;

#[cfg(feature = "led-strip")]
pub mod led_strip;

#[cfg(feature = "one_wire")]
pub mod one_wire;

#[cfg(feature = "power")]
pub mod power;

#[cfg(feature = "pwm")]
pub mod pwm;

#[cfg(feature = "real-time-clock")]
pub mod real_time_clock;

#[cfg(feature = "sensor")]
pub mod sensor;

#[cfg(feature = "spi")]
pub mod spi;

#[cfg(feature = "uart")]
pub mod uart;

#[cfg(feature = "usb-device")]
pub mod usb_device;

#[cfg(feature = "watchdog")]
pub mod watchdog;
