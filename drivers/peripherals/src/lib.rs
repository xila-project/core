//! Shared base for peripheral device nodes.
//!
//! A class adapter (UART, I2C, SPI, ...) implements [`PeripheralHandle`] over the
//! embedded-hal or embedded-io handle it owns, then wraps it in
//! [`PeripheralDevice`]. The class also implements [`DeviceClass`], whose `mount`
//! method mounts the handle under `/devices/<class>/<name>`. Applications use the
//! ordinary `File` API (open, read, write, poll, close) and receive no new public
//! API from this crate.
//!
//! The base defines no control commands. Each class defines its own commands
//! with `file_system::define_command!` using a distinct kind byte (for example
//! `b'u'` for UART, `b'i'` for I2C, `b's'` for SPI, `b'a'` for ADC and `b'I'` for I2S). Command
//! input and output structs must be versioned, `#[repr(C)]`, and live in the
//! class module.
#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

#[cfg(feature = "adc")]
pub mod adc;
#[cfg(feature = "can")]
pub mod can;
#[cfg(feature = "dac")]
pub mod dac;
mod device;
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
#[cfg(feature = "vfs")]
mod mount;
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

pub use device::{PeripheralDevice, PeripheralHandle};
#[cfg(feature = "vfs")]
pub use mount::{DeviceClass, mount_peripheral};
