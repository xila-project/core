//! Frames of the MQTT client device.
//!
//! A frame is one kind byte, a 16-bit little endian body length and the body.

use alloc::vec::Vec;
use device::mqtt::{
    ABI_VERSION, COMMAND_CONNECT, COMMAND_DISCONNECT, COMMAND_PUBLISH, COMMAND_SUBSCRIBE,
    COMMAND_UNSUBSCRIBE, CONNECT_CLEAN_SESSION, CONNECT_FLAGS, CONNECT_TLS, CONNECT_WILL,
    CONNECT_WILL_FLAGS, EVENT_COMPLETED, EVENT_CONNECTED, EVENT_DISCONNECTED, EVENT_MESSAGE,
    HEADER_SIZE, MAXIMUM_QUALITY, PROTOCOL_3_1_1, PROTOCOL_5, PUBLISH_FLAGS, PUBLISH_QUALITY_MASK,
    PUBLISH_RETAIN,
};
#[cfg(feature = "mqtt_last_will")]
use device::mqtt::{
    CONNECT_WILL_QUALITY_MASK, CONNECT_WILL_QUALITY_SHIFT, CONNECT_WILL_RETAIN,
    MAXIMUM_WILL_TOPIC_LENGTH,
};
use io_error::{Kind, Result};

/// The most that the other fields of the `CONNECT` packet and those of the packet of the command
/// need, less the header of the command frame. The client library `minimq` 0.13 needs 18 bytes
/// (MQTT 3.1.1 without credentials) to 43 bytes (MQTT 5 with a will), and one more for a packet
/// above 16 KiB. The tests write the largest frames that this limit permits.
const PACKET_FIELDS: usize = 44;
/// The longest client identifier of the client library, also when an MQTT 5 broker assigns it.
const MAXIMUM_IDENTIFIER_LENGTH: usize = 64;

/// A parsed `CONNECT` command. The fields borrow the frame.
pub(super) struct Connect<'a> {
    pub version: u8,
    pub clean_session: bool,
    pub tls: bool,
    pub keep_alive: u16,
    pub port: u16,
    pub host: &'a str,
    pub client_identifier: &'a str,
    pub user_name: &'a str,
    pub password: &'a [u8],
    #[cfg(feature = "mqtt_last_will")]
    pub will: Option<Will<'a>>,
}

impl Connect<'_> {
    /// The part of the transmit buffer that a frame of a command with an acknowledgement cannot
    /// use. The client library keeps the size of the `CONNECT` packet free.
    pub(super) fn reserved_size(&self) -> usize {
        let identifier = if self.version == PROTOCOL_5 && self.client_identifier.is_empty() {
            MAXIMUM_IDENTIFIER_LENGTH
        } else {
            self.client_identifier.len()
        };
        #[cfg(feature = "mqtt_last_will")]
        let will = self
            .will
            .as_ref()
            .map_or(0, |will| will.topic.len() + will.payload.len());
        #[cfg(not(feature = "mqtt_last_will"))]
        let will = 0;
        PACKET_FIELDS + identifier + self.user_name.len() + self.password.len() + will
    }
}

/// The last will of a `CONNECT` command.
#[cfg(feature = "mqtt_last_will")]
pub(super) struct Will<'a> {
    pub quality: u8,
    pub retain: bool,
    pub topic: &'a str,
    pub payload: &'a [u8],
}

/// A parsed command. The fields borrow the frame.
pub(super) enum Command<'a> {
    Connect(Connect<'a>),
    Subscribe {
        identifier: u16,
        quality: u8,
        filter: &'a str,
    },
    Unsubscribe {
        identifier: u16,
        filter: &'a str,
    },
    Publish {
        identifier: u16,
        quality: u8,
        retain: bool,
        topic: &'a str,
        payload: &'a [u8],
    },
    Disconnect,
}

/// A cursor over the body of a frame.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8]> {
        if self.0.len() < length {
            return Err(Kind::InvalidArgument);
        }
        let (head, tail) = self.0.split_at(length);
        self.0 = tail;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn word(&mut self) -> Result<u16> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn string(&mut self, length: usize) -> Result<&'a str> {
        core::str::from_utf8(self.take(length)?).map_err(|_| Kind::InvalidArgument)
    }

    /// A string with a one byte length.
    fn short_bytes(&mut self) -> Result<&'a [u8]> {
        let length = usize::from(self.byte()?);
        self.take(length)
    }

    fn rest(&mut self) -> &'a [u8] {
        core::mem::take(&mut self.0)
    }

    fn finish(&self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Kind::InvalidArgument)
        }
    }
}

fn quality(value: u8) -> Result<u8> {
    if value > MAXIMUM_QUALITY {
        return Err(Kind::InvalidArgument);
    }
    Ok(value)
}

#[cfg(feature = "mqtt_last_will")]
impl<'a> Will<'a> {
    fn read(body: &mut Reader<'a>, flags: u8) -> Result<Self> {
        let topic = core::str::from_utf8(body.short_bytes()?).map_err(|_| Kind::InvalidArgument)?;
        // A topic name of a publication cannot hold a wildcard.
        if topic.is_empty()
            || topic.len() > MAXIMUM_WILL_TOPIC_LENGTH
            || topic.contains(['+', '#', '\0'])
        {
            return Err(Kind::InvalidArgument);
        }
        Ok(Self {
            quality: quality((flags & CONNECT_WILL_QUALITY_MASK) >> CONNECT_WILL_QUALITY_SHIFT)?,
            retain: flags & CONNECT_WILL_RETAIN != 0,
            topic,
            payload: body.short_bytes()?,
        })
    }
}

impl<'a> Command<'a> {
    /// Whether the broker acknowledges the command. The client keeps it until that moment.
    pub(super) fn is_acknowledged(&self) -> bool {
        match self {
            Self::Subscribe { .. } | Self::Unsubscribe { .. } => true,
            Self::Publish { quality, .. } => *quality != 0,
            Self::Connect(_) | Self::Disconnect => false,
        }
    }

    /// Parse one complete frame. Reject a length that differs from the frame size.
    pub(super) fn parse(frame: &'a [u8]) -> Result<Self> {
        if frame.len() < HEADER_SIZE {
            return Err(Kind::InvalidArgument);
        }
        let length = usize::from(u16::from_le_bytes([frame[1], frame[2]]));
        if frame.len() - HEADER_SIZE != length {
            return Err(Kind::InvalidArgument);
        }
        let mut body = Reader(&frame[HEADER_SIZE..]);
        let command = match frame[0] {
            COMMAND_CONNECT => {
                if body.word()? != ABI_VERSION {
                    return Err(Kind::InvalidArgument);
                }
                let version = body.byte()?;
                if version != PROTOCOL_3_1_1 && version != PROTOCOL_5 {
                    return Err(Kind::InvalidArgument);
                }
                let flags = body.byte()?;
                if flags & !CONNECT_FLAGS != 0
                    || (flags & CONNECT_WILL == 0 && flags & CONNECT_WILL_FLAGS != 0)
                {
                    return Err(Kind::InvalidArgument);
                }
                if flags & CONNECT_WILL != 0 && !cfg!(feature = "mqtt_last_will") {
                    return Err(Kind::Unsupported);
                }
                let keep_alive = body.word()?;
                let port = body.word()?;
                if body.word()? != 0 {
                    return Err(Kind::InvalidArgument);
                }
                let host =
                    core::str::from_utf8(body.short_bytes()?).map_err(|_| Kind::InvalidArgument)?;
                let client_identifier =
                    core::str::from_utf8(body.short_bytes()?).map_err(|_| Kind::InvalidArgument)?;
                let user_name =
                    core::str::from_utf8(body.short_bytes()?).map_err(|_| Kind::InvalidArgument)?;
                let password = body.short_bytes()?;
                #[cfg(feature = "mqtt_last_will")]
                let will = if flags & CONNECT_WILL != 0 {
                    Some(Will::read(&mut body, flags)?)
                } else {
                    None
                };
                body.finish()?;
                // MQTT 3.1.1 allows a password only with a user name.
                if host.is_empty() || port == 0 || (user_name.is_empty() && !password.is_empty()) {
                    return Err(Kind::InvalidArgument);
                }
                Self::Connect(Connect {
                    version,
                    clean_session: flags & CONNECT_CLEAN_SESSION != 0,
                    tls: flags & CONNECT_TLS != 0,
                    keep_alive,
                    port,
                    host,
                    client_identifier,
                    user_name,
                    password,
                    #[cfg(feature = "mqtt_last_will")]
                    will,
                })
            }
            COMMAND_SUBSCRIBE => {
                let identifier = body.word()?;
                let quality = quality(body.byte()?)?;
                let filter =
                    core::str::from_utf8(body.rest()).map_err(|_| Kind::InvalidArgument)?;
                if filter.is_empty() {
                    return Err(Kind::InvalidArgument);
                }
                Self::Subscribe {
                    identifier,
                    quality,
                    filter,
                }
            }
            COMMAND_UNSUBSCRIBE => {
                let identifier = body.word()?;
                let filter =
                    core::str::from_utf8(body.rest()).map_err(|_| Kind::InvalidArgument)?;
                if filter.is_empty() {
                    return Err(Kind::InvalidArgument);
                }
                Self::Unsubscribe { identifier, filter }
            }
            COMMAND_PUBLISH => {
                let identifier = body.word()?;
                let flags = body.byte()?;
                if flags & !PUBLISH_FLAGS != 0 {
                    return Err(Kind::InvalidArgument);
                }
                let topic_length = usize::from(body.word()?);
                let topic = body.string(topic_length)?;
                if topic.is_empty() {
                    return Err(Kind::InvalidArgument);
                }
                Self::Publish {
                    identifier,
                    quality: quality(flags & PUBLISH_QUALITY_MASK)?,
                    retain: flags & PUBLISH_RETAIN != 0,
                    topic,
                    payload: body.rest(),
                }
            }
            COMMAND_DISCONNECT => {
                body.finish()?;
                Self::Disconnect
            }
            _ => return Err(Kind::InvalidArgument),
        };
        Ok(command)
    }
}

/// Start an event frame with the given kind. The body length is written by `finish_frame`.
fn start_frame(kind: u8, body_length: usize) -> Result<Vec<u8>> {
    let mut frame = Vec::new();
    frame
        .try_reserve_exact(HEADER_SIZE + body_length)
        .map_err(|_| Kind::OutOfMemory)?;
    frame.push(kind);
    frame.extend_from_slice(&[0, 0]);
    Ok(frame)
}

fn finish_frame(mut frame: Vec<u8>) -> Result<Vec<u8>> {
    let length = u16::try_from(frame.len() - HEADER_SIZE).map_err(|_| Kind::MessageTooLarge)?;
    frame[1..HEADER_SIZE].copy_from_slice(&length.to_le_bytes());
    Ok(frame)
}

pub(super) fn connected(session_present: bool) -> Result<Vec<u8>> {
    let mut frame = start_frame(EVENT_CONNECTED, 1)?;
    frame.push(u8::from(session_present));
    finish_frame(frame)
}

pub(super) fn completed(identifier: u16) -> Result<Vec<u8>> {
    let mut frame = start_frame(EVENT_COMPLETED, 2)?;
    frame.extend_from_slice(&identifier.to_le_bytes());
    finish_frame(frame)
}

pub(super) fn message(quality: u8, retain: bool, topic: &str, payload: &[u8]) -> Result<Vec<u8>> {
    let topic_length = u16::try_from(topic.len()).map_err(|_| Kind::MessageTooLarge)?;
    let mut frame = start_frame(EVENT_MESSAGE, 3 + topic.len() + payload.len())?;
    frame.push(quality | if retain { PUBLISH_RETAIN } else { 0 });
    frame.extend_from_slice(&topic_length.to_le_bytes());
    frame.extend_from_slice(topic.as_bytes());
    frame.extend_from_slice(payload);
    finish_frame(frame)
}

/// The size of the `DISCONNECTED` event frame.
pub(super) const DISCONNECTED_SIZE: usize = HEADER_SIZE + 2;

/// Build the last event without allocation.
pub(super) fn disconnected(kind: Option<Kind>) -> [u8; DISCONNECTED_SIZE] {
    let [low, high] = kind.map_or(0, Kind::id).to_le_bytes();
    [EVENT_DISCONNECTED, 2, 0, low, high]
}
