//! Read-only USB device status under `/devices/usb`.
//!
//! Use [`GET_STATUS`] to read the current bus state. Plain reads and writes
//! are unsupported. A class can expose its own data through a separate node.

use file_system::{Path, define_command};

/// Directory for USB device controller nodes, for example `/devices/usb/usb0`.
pub const DIRECTORY: &Path = Path::from_str("/devices/usb");

/// Version of the USB device status payload.
pub const ABI_VERSION: u16 = 1;
/// The controller runs and a host or bus power is present. A bus reset keeps this
/// bit. A controller without VBUS detection sets it when it starts, and a removed
/// cable shows as [`SUSPENDED`].
pub const ENABLED: u16 = 1 << 0;
/// The host selected a configuration.
pub const CONFIGURED: u16 = 1 << 1;
/// The bus is suspended. This can occur while a configuration is selected.
pub const SUSPENDED: u16 = 1 << 2;

shared::plain_data! {
    #[repr(C)]
    /// State of a USB device controller.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct StatusAbi {
        /// [`ABI_VERSION`].
        pub version: u16,
        /// Combination of [`ENABLED`], [`CONFIGURED`] and [`SUSPENDED`].
        pub flags: u16,
    }
}

define_command!(GET_STATUS, Read, crate::kind::USB_DEVICE, 0, (), StatusAbi);
