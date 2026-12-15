//! The MQTT client device.
//!
//! The Cargo feature `mqtt` adds `MqttClientDevice`, a character device. Mount it at
//! `/devices/network/mqtt_client`. Each opening of the device is one MQTT session with one
//! broker. The client is `minimq`. It speaks MQTT 3.1.1 and MQTT 5, sends the keep-alive
//! packets and runs the QoS 0, 1 and 2 handshakes. See
//! [Core #1258](https://github.com/xila-project/core/issues/1258) for the design decisions.
//!
//! # Frames
//!
//! Applications and the device exchange frames. The module `device::mqtt` defines the frame
//! layouts, the kind numbers and the ABI version. The frame codec in this module parses
//! command frames and builds event frames. It rejects a frame with an unknown kind or flag, a
//! version other than `device::mqtt::ABI_VERSION`, a non-zero reserved field, a password
//! without a user name and a length that differs from the frame size.

// The device that uses the frame codec follows in the next change.
#[allow(dead_code)]
mod frame;
#[cfg(test)]
mod tests;

/// Parse one command frame. Returns whether the frame is valid.
#[cfg(feature = "fuzzing")]
pub(crate) fn parse_command(frame: &[u8]) -> bool {
    frame::Command::parse(frame).is_ok()
}

/// The sizes of the buffers that a session allocates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Configuration {
    /// The size of the largest incoming MQTT packet, in bytes.
    pub receive_buffer_size: u16,
    /// The size of the transmit buffer, in bytes. It also limits the size of a command frame.
    pub transmit_buffer_size: u16,
}

impl Configuration {
    /// 1 KiB for each buffer.
    pub const DEFAULT: Self = Self {
        receive_buffer_size: 1024,
        transmit_buffer_size: 1024,
    };
}

impl Default for Configuration {
    fn default() -> Self {
        Self::DEFAULT
    }
}
