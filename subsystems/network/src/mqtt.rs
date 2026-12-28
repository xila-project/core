//! The MQTT client device.
//!
//! The Cargo feature `mqtt` adds [`MqttClientDevice`], a character device. Mount it at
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
//!
//! # Sessions
//!
//! The first command must be `CONNECT`. The device accepts it at once and connects in the
//! background. Later commands wait in a queue of one. Another `CONNECT` fails with
//! `InvalidState`. After the session ends, every `write` fails with `BrokenPipe`. Before the first
//! `CONNECT`, `read` fails with `NotConnected`.
//!
//! A command waits while the buffers or the slots of the client hold publications that the broker
//! has not acknowledged. The wait ends when the broker acknowledges them. `write` refuses a
//! command that cannot fit an empty buffer. See "Size of a command".
//!
//! The application writes `DISCONNECT`, or closes the device, to end the session. When the
//! application closes the device, the session sends the commands that the device accepted: the
//! command that runs has two seconds to finish, and the commands that wait have two more. The
//! session then sends the `DISCONNECT` packet. A session with a last will sends that packet
//! only after the `DISCONNECT` command. After a close without this command, the broker
//! publishes the will. A connection that is still under way keeps its limit of fifteen
//! seconds. The name resolution, the connection, the TLS handshake and the MQTT handshake
//! share that limit. The session does not wait for acknowledgements.
//! The application must write `DISCONNECT` and read until `DISCONNECTED` when it needs the end
//! state of the session. It must wait for the results of its commands before `DISCONNECT`.
//!
//! A session without an error then closes the connection, over TLS with `close_notify`. It
//! waits at most two seconds for the broker, then aborts the connection. When a command does
//! not finish in time after a close of the device, the session sends no `DISCONNECT` packet,
//! but closes the connection in the same way. A session with another error aborts it at once.
//!
//! The `DISCONNECT` packet also has two seconds. Thus a session with a connection ends at most
//! eight seconds after a close of the device, and at most four seconds after the `DISCONNECT`
//! command. A close while the connection opens takes at most 21 seconds.
//!
//! # Readiness
//!
//! A readiness probe looks at the session of its opening. During a session, the device is ready
//! to read when an event waits, and ready to write when the command queue has room. Before
//! `CONNECT` and after the end of the session, both directions are ready, because an operation
//! returns at once. The end of the session also reports `HANGUP`. The session task notifies the
//! readiness hub after each of these changes, when the network stack woke it.
//!
//! # Size of a command
//!
//! `write` fails with `MessageTooLarge` when a frame is not at least eight bytes shorter than the
//! transmit buffer. Such a QoS 0 publication always fits.
//!
//! A QoS 1 or 2 publication, a `SUBSCRIBE` and an `UNSUBSCRIBE` have less room. They stay in the
//! transmit buffer until the broker acknowledges them, and the client keeps the size of the
//! `CONNECT` packet free there. `write` fails with `MessageTooLarge` when such a frame is larger
//! than the transmit buffer less the sum of:
//!
//! - 44 bytes;
//! - the client identifier, or 64 bytes for an empty one with MQTT 5, because the broker assigns
//!   one;
//! - the user name, the password, the will topic and the will payload.
//!
//! For example, a client identifier of 64 bytes, and a user name and a password of 128 bytes
//! each, leave 660 bytes for a frame in the default buffer of 1 KiB. The session continues after
//! the error. Send a long message that needs no acknowledgement with QoS 0.
//!
//! The limit is a simple rule for all sessions, not the exact room. The client could send a frame
//! that is up to 26 bytes longer (MQTT 3.1.1) or 11 bytes longer (MQTT 5). A short client
//! identifier from the broker adds up to 64 bytes to this difference.
//!
//! `write` does not check the maximum packet size of an MQTT 5 broker, because the client library
//! does not tell it. A longer command ends the session with `MessageTooLarge` in `DISCONNECTED`.
//!
//! # Results
//!
//! A command can carry an identifier. The device returns it in a `COMPLETED` event when the
//! broker acknowledged the command, or when a QoS 0 publication left. A command that has no
//! such event at the end of the session has an unknown state. See `device::mqtt`. A session
//! keeps at most eight identifiers, because the client library waits for at most eight
//! acknowledgements.
//!
//! # Memory
//!
//! A session allocates its buffers when it starts. [`Configuration`] sets the receive and
//! transmit buffers of the client. The receive buffer must hold the largest incoming packet.
//! The transmit buffer must hold the largest command frame, with eight bytes more. It must also
//! hold the commands that wait for an acknowledgement, with the size of the `CONNECT` packet. A
//! plain TCP session adds two socket buffers of 1 KiB. The table of the results has 128 bytes. A
//! TLS session adds the buffers of the TLS service. One incoming message waits in a queue, one
//! more waits for the application to read it, and one more waits for room in the queue. While
//! they wait, the session does not read from the broker.
//!
//! # Errors
//!
//! Any failure of the session ends it. The `DISCONNECTED` event holds the error kind. A broker
//! that rejects the connection or a subscription gives `ProtocolError`. A `CONNECT`
//! packet that does not fit the transmit buffer, or a command that is too long for the broker,
//! gives `MessageTooLarge`. A client identifier longer than 64 bytes gives `InvalidArgument`.
//!
//! # Limits
//!
//! - A refused command ends the session with `ProtocolError`, and no event names the command.
//! - An MQTT 3.1.1 session without a clean session has no QoS 2 publications, also when the
//!   broker did not resume it. `write` fails with `Unsupported`, and the session continues. The
//!   client library starts its packet identifiers at 1 again for each opening, so the broker can
//!   discard and acknowledge a new message.
//! - The device carries no MQTT 5 properties or enhanced authentication.
//! - The last will needs the Cargo feature `mqtt_last_will`. Without it, a `CONNECT` with a
//!   will fails with `Unsupported`. See `device::mqtt` for the layout and for the ends of a
//!   session that publish the will.
//! - TLS needs the Cargo feature `transport_layer_security` and [`MqttClientDevice::with_tls`].
//!   Without them, a `CONNECT` that asks for TLS ends the session with `Unsupported`. TLS needs
//!   synchronized network time: before the first synchronization, the session ends with
//!   `InvalidState`. A broker that uses a private certificate authority needs that authority in
//!   the trust store. A TLS session keeps one TLS connection slot for its whole life.
//! - The application must read events. A session that waits for the application stops
//!   sending the keep-alive packets, and the broker can close it.
//! - A blocking `write` can wait for ever when the application does not read events. While the
//!   event queue is full, the session waits for room in it and takes no commands. When the
//!   command queue is full, the next `write` waits. An application with one task and blocking
//!   reads and writes must open the device in non-blocking mode and poll it, or read and write
//!   from two tasks.

mod device;
mod frame;
mod session;
#[cfg(test)]
mod tests;

pub use device::MqttClientDevice;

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
