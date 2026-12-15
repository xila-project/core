//! MQTT client device ABI for `/devices/network/mqtt_client`.
//!
//! Each opening of the device is one session with one broker. An application
//! writes command frames and reads event frames. The byte stream uses
//! little-endian integers.
//!
//! # Frames
//!
//! A frame is a kind byte, a body length as an unsigned 16-bit number and the
//! body. Strings are UTF-8. A string with a one byte length holds up to 255
//! bytes. One `write` carries exactly one command frame. A `write` that
//! carries a partial frame, two frames or a frame longer than the transmit
//! buffer fails. A `read` returns bytes of the event stream. An event frame
//! can span several `read` calls.
//!
//! ## Commands
//!
//! | Kind | Command | Body |
//! |---|---|---|
//! | [`COMMAND_CONNECT`] | connect | version `u16` ([`ABI_VERSION`]), protocol `u8` ([`PROTOCOL_3_1_1`] or [`PROTOCOL_5`]), flags `u8`, keep-alive seconds `u16`, port `u16`, reserved `u16` (zero), host, client identifier, user name, password (each with a one byte length) |
//! | [`COMMAND_SUBSCRIBE`] | subscribe | maximum QoS `u8`, topic filter (rest of the body) |
//! | [`COMMAND_UNSUBSCRIBE`] | unsubscribe | topic filter (rest of the body) |
//! | [`COMMAND_PUBLISH`] | publish | flags `u8`, topic length `u16`, topic, payload (rest of the body) |
//! | [`COMMAND_DISCONNECT`] | disconnect | none |
//!
//! Connect flags: [`CONNECT_CLEAN_SESSION`] and [`CONNECT_TLS`]. Publish
//! flags: bits 0 and 1 are the QoS (0 to 2), [`PUBLISH_RETAIN`] is the retain
//! flag. The device rejects a frame with an unknown flag, a version other
//! than [`ABI_VERSION`] or a non-zero reserved field with `InvalidArgument`.
//!
//! ## Events
//!
//! | Kind | Event | Body |
//! |---|---|---|
//! | [`EVENT_CONNECTED`] | connected | `1` if the broker resumed a session, otherwise `0` |
//! | [`EVENT_MESSAGE`] | message | flags `u8` (as for publish), topic length `u16`, topic, payload (rest of the body) |
//! | [`EVENT_DISCONNECTED`] | disconnected | I/O error kind `u16`, or `0` after a disconnect command |
//!
//! [`EVENT_DISCONNECTED`] is the last event. After the application has read
//! it, `read` returns zero.

/// Version of the frame layouts in this module. The connect command carries it.
pub const ABI_VERSION: u16 = 1;

/// Size of the frame header: the kind byte and the 16-bit body length.
pub const HEADER_SIZE: usize = 3;

pub const COMMAND_CONNECT: u8 = 0x01;
pub const COMMAND_SUBSCRIBE: u8 = 0x02;
pub const COMMAND_UNSUBSCRIBE: u8 = 0x03;
pub const COMMAND_PUBLISH: u8 = 0x04;
pub const COMMAND_DISCONNECT: u8 = 0x05;

pub const EVENT_CONNECTED: u8 = 0x81;
pub const EVENT_MESSAGE: u8 = 0x82;
pub const EVENT_DISCONNECTED: u8 = 0x83;

/// The protocol value of MQTT 3.1.1 in the connect command.
pub const PROTOCOL_3_1_1: u8 = 4;
/// The protocol value of MQTT 5 in the connect command.
pub const PROTOCOL_5: u8 = 5;

/// Ask for a clean session. MQTT 5 sessions always start clean.
pub const CONNECT_CLEAN_SESSION: u8 = 1 << 0;
/// Connect over Transport Layer Security.
pub const CONNECT_TLS: u8 = 1 << 1;
pub const CONNECT_FLAGS: u8 = CONNECT_CLEAN_SESSION | CONNECT_TLS;

/// The bits of the publish flags that hold the QoS.
pub const PUBLISH_QUALITY_MASK: u8 = 0b11;
/// The highest QoS.
pub const MAXIMUM_QUALITY: u8 = 2;
pub const PUBLISH_RETAIN: u8 = 1 << 2;
pub const PUBLISH_FLAGS: u8 = PUBLISH_QUALITY_MASK | PUBLISH_RETAIN;
