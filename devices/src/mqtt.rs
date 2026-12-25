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
//! buffer fails. A command that waits for an acknowledgement has less room,
//! because the device also needs room for the connect packet. A longer one fails
//! with `MessageTooLarge`, and the session continues. A `read` returns bytes of
//! the event stream. An event frame can span several `read` calls.
//!
//! ## Commands
//!
//! | Kind | Command | Body |
//! |---|---|---|
//! | [`COMMAND_CONNECT`] | connect | version `u16` ([`ABI_VERSION`]), protocol `u8` ([`PROTOCOL_3_1_1`] or [`PROTOCOL_5`]), flags `u8`, keep-alive seconds `u16`, port `u16`, reserved `u16` (zero), host, client identifier, user name, password (each with a one byte length); with [`CONNECT_WILL`], also the will topic and the will payload (each with a one byte length) |
//! | [`COMMAND_SUBSCRIBE`] | subscribe | identifier `u16`, maximum QoS `u8`, topic filter (rest of the body) |
//! | [`COMMAND_UNSUBSCRIBE`] | unsubscribe | identifier `u16`, topic filter (rest of the body) |
//! | [`COMMAND_PUBLISH`] | publish | identifier `u16`, flags `u8`, topic length `u16`, topic, payload (rest of the body) |
//! | [`COMMAND_DISCONNECT`] | disconnect | none |
//!
//! Connect flags: [`CONNECT_CLEAN_SESSION`], [`CONNECT_TLS`],
//! [`CONNECT_WILL`], [`CONNECT_WILL_RETAIN`] and the will QoS in the bits of
//! [`CONNECT_WILL_QUALITY_MASK`]. Publish flags: bits 0 and 1 are the QoS
//! (0 to 2), [`PUBLISH_RETAIN`] is the retain flag. The device rejects a frame with an unknown flag, a version other
//! than [`ABI_VERSION`] or a non-zero reserved field with `InvalidArgument`.
//!
//! ## Events
//!
//! | Kind | Event | Body |
//! |---|---|---|
//! | [`EVENT_CONNECTED`] | connected | `1` if the broker resumed a session, otherwise `0` |
//! | [`EVENT_MESSAGE`] | message | flags `u8` (as for publish), topic length `u16`, topic, payload (rest of the body) |
//! | [`EVENT_COMPLETED`] | completed | identifier `u16` of the command |
//! | [`EVENT_DISCONNECTED`] | disconnected | I/O error kind `u16`, or `0` after a disconnect command |
//!
//! ## Results of the commands
//!
//! The application selects the identifier of a command. The device returns it
//! in one [`EVENT_COMPLETED`]. With [`NO_IDENTIFIER`], the command has no
//! result. The device does not check that an identifier is unique. The results
//! can arrive in another order than the commands.
//!
//! | Command | The completed event tells that |
//! |---|---|
//! | subscribe, unsubscribe | the broker accepted the command |
//! | publish, QoS 1 | the broker has the message (`PUBACK`) |
//! | publish, QoS 2 | the broker has the message and the handshake is complete (`PUBCOMP`) |
//! | publish, QoS 0 | the client sent the message; the broker can have lost it |
//!
//! The broker can grant a lower QoS than a subscription asks. The subscription
//! is then completed too.
//!
//! A session with [`PROTOCOL_3_1_1`] and without [`CONNECT_CLEAN_SESSION`] has
//! no QoS 2 publications, also when the broker did not resume it. The `write`
//! fails with `Unsupported`, and the session continues. The broker could take
//! the message for one of an earlier connection, discard it and acknowledge
//! it. Use QoS 1 or a clean session.
//!
//! There is no event for a failure. A command that the broker refuses ends the
//! session, and so does a lost connection. When [`EVENT_DISCONNECTED`] arrives,
//! each command without a result has an unknown state: the broker can have the
//! message or not. The application publishes it again in a new session. An
//! application that needs the results waits for them before the disconnect
//! command, because the session does not wait for acknowledgements at its end.
//!
//! ## Last will
//!
//! The broker publishes the will when it loses the client. The will topic has
//! 1 to [`MAXIMUM_WILL_TOPIC_LENGTH`] bytes. The will flags without
//! [`CONNECT_WILL`] are invalid. A device without last will support fails a
//! connect command with [`CONNECT_WILL`] with `Unsupported`.
//!
//! The disconnect command makes the broker discard the will. A session with a
//! will that ends in another way, also when the application closes the device
//! without a disconnect command, closes the connection without the MQTT
//! `DISCONNECT` packet. The broker then publishes the will.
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
pub const EVENT_COMPLETED: u8 = 0x84;

/// The identifier of a command that needs no [`EVENT_COMPLETED`].
pub const NO_IDENTIFIER: u16 = 0;

/// The protocol value of MQTT 3.1.1 in the connect command.
pub const PROTOCOL_3_1_1: u8 = 4;
/// The protocol value of MQTT 5 in the connect command.
pub const PROTOCOL_5: u8 = 5;

/// Ask for a clean session. MQTT 5 sessions always start clean.
pub const CONNECT_CLEAN_SESSION: u8 = 1 << 0;
/// Connect over Transport Layer Security.
pub const CONNECT_TLS: u8 = 1 << 1;
/// The connect command carries a last will.
pub const CONNECT_WILL: u8 = 1 << 2;
/// The broker retains the will message.
pub const CONNECT_WILL_RETAIN: u8 = 1 << 3;
/// The position of the will QoS in the connect flags.
pub const CONNECT_WILL_QUALITY_SHIFT: u8 = 4;
/// The bits of the connect flags that hold the will QoS.
pub const CONNECT_WILL_QUALITY_MASK: u8 = 0b11 << CONNECT_WILL_QUALITY_SHIFT;
/// The flags that need [`CONNECT_WILL`], and that flag.
pub const CONNECT_WILL_FLAGS: u8 = CONNECT_WILL | CONNECT_WILL_RETAIN | CONNECT_WILL_QUALITY_MASK;
pub const CONNECT_FLAGS: u8 = CONNECT_CLEAN_SESSION | CONNECT_TLS | CONNECT_WILL_FLAGS;
/// The longest will topic, in bytes.
pub const MAXIMUM_WILL_TOPIC_LENGTH: usize = 128;

/// The bits of the publish flags that hold the QoS.
pub const PUBLISH_QUALITY_MASK: u8 = 0b11;
/// The highest QoS.
pub const MAXIMUM_QUALITY: u8 = 2;
pub const PUBLISH_RETAIN: u8 = 1 << 2;
pub const PUBLISH_FLAGS: u8 = PUBLISH_QUALITY_MASK | PUBLISH_RETAIN;
