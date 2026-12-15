//! USB device controller and class registration contracts.
//!
//! The controller provides endpoint allocation and bus operations. The
//! Embassy stack handles enumeration and the control pipe. A board registers
//! its classes on one builder before it starts the device. Class state and
//! descriptor buffers are supplied by the caller.

use portable_atomic::{AtomicU8, Ordering};

pub use embassy_usb::driver::Driver as UsbDeviceController;
pub use embassy_usb::{Builder, Handler};

/// Registers one class on a USB device and returns the handles that run it.
///
/// The board controls registration order and supplies enough interfaces,
/// endpoints, and descriptor space for the selected classes.
pub trait UsbDeviceClass<'device, Controller: UsbDeviceController<'device>> {
    type Registered;

    fn register(self, builder: &mut Builder<'device, Controller>) -> Self::Registered;
}

const ENABLED: u8 = 1 << 0;
const CONFIGURED: u8 = 1 << 1;
const SUSPENDED: u8 = 1 << 2;

/// Snapshot of the bus state.
///
/// `enabled` is set while the controller runs and a host or bus power is
/// present. A bus reset keeps it and clears the other fields, so an attached
/// device that the host has not configured differs from a device that is off.
/// A suspended device can retain its configuration. A controller without VBUS
/// detection sets `enabled` when it starts, and a removed cable shows as
/// `suspended`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BusStatus {
    pub enabled: bool,
    pub configured: bool,
    pub suspended: bool,
}

/// State shared by the USB bus handler and status readers.
#[derive(Default)]
pub struct BusState {
    flags: AtomicU8,
}

impl BusState {
    pub const fn new() -> Self {
        Self {
            flags: AtomicU8::new(0),
        }
    }

    pub fn status(&self) -> BusStatus {
        let flags = self.flags.load(Ordering::Relaxed);
        BusStatus {
            enabled: flags & ENABLED != 0,
            configured: flags & CONFIGURED != 0,
            suspended: flags & SUSPENDED != 0,
        }
    }

    /// Creates the handler to register on the same builder as the classes.
    /// Use one handler per device.
    pub const fn handler(&self) -> BusStateHandler<'_> {
        BusStateHandler(self)
    }
}

/// Records bus events delivered by the device stack.
pub struct BusStateHandler<'device>(&'device BusState);

impl BusStateHandler<'_> {
    fn set(&mut self, flag: u8, value: bool) {
        if value {
            self.0.flags.fetch_or(flag, Ordering::Relaxed);
        } else {
            self.0.flags.fetch_and(!flag, Ordering::Relaxed);
        }
    }
}

impl Handler for BusStateHandler<'_> {
    fn enabled(&mut self, enabled: bool) {
        if enabled {
            self.set(ENABLED, true);
        } else {
            self.0.flags.store(0, Ordering::Relaxed);
        }
    }

    fn reset(&mut self) {
        self.0.flags.fetch_and(ENABLED, Ordering::Relaxed);
    }

    fn configured(&mut self, configured: bool) {
        self.set(CONFIGURED, configured);
    }

    fn suspended(&mut self, suspended: bool) {
        self.set(SUSPENDED, suspended);
    }
}

#[cfg(test)]
mod tests;
