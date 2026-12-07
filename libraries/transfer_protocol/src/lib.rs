//! Frames and messages of the Xila device transfer protocol.
//!
//! The protocol copies files to and from a running board and starts
//! executables on it over a byte stream, normally the serial console. The
//! design is in Core decision record 0347.
//!
//! - One frame is one text line: [`FRAME_PREFIX`], the Base64 encoding of the
//!   payload, then a line feed. The payload is a message kind byte, the message
//!   body and a little-endian CRC-32 of the kind and body.
//! - [`LineDecoder`] reports console text and starts a fresh frame at each
//!   prefix, so text on the same line does not consume frame buffer space.
//! - The crate does not allocate and has no dependency. Every buffer has a
//!   fixed size: [`MAXIMUM_LINE`] bytes for a line, [`MAXIMUM_PAYLOAD`] bytes
//!   for a decoded payload.

#![no_std]

mod base64;
mod crc;
mod message;

pub use crc::crc32;
pub use message::{EntryKind, FailureCode, Message};

/// Protocol version that [`Message::Hello`] and [`Message::Welcome`] carry.
pub const VERSION: u8 = 1;

/// Characters that start a frame on a line.
pub const FRAME_PREFIX: &[u8] = b"~XT";

/// Byte that ends a session when the responder receives it (Control+C).
pub const INTERRUPT: u8 = 0x03;

/// Largest number of file bytes in one [`Message::WriteData`] or [`Message::Data`].
pub const MAXIMUM_DATA: usize = 512;

/// Largest path, in bytes.
pub const MAXIMUM_PATH: usize = 255;

/// Largest argument list of [`Message::Run`], in bytes.
pub const MAXIMUM_ARGUMENTS: usize = 255;

/// Largest failure or entry name text, in bytes.
pub const MAXIMUM_TEXT: usize = 255;

/// Largest message body. [`Message::Run`] is the largest message: a path and
/// an argument list, each with a two-byte length.
pub const MAXIMUM_BODY: usize = 2 + MAXIMUM_PATH + 2 + MAXIMUM_ARGUMENTS;

/// Largest payload: kind, body and CRC-32.
pub const MAXIMUM_PAYLOAD: usize = 1 + MAXIMUM_BODY + 4;

/// Largest frame line, line feed included.
pub const MAXIMUM_LINE: usize = FRAME_PREFIX.len() + base64::encoded_length(MAXIMUM_PAYLOAD) + 1;

/// Error of frame encoding or decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A field is larger than its limit, or the output buffer is too small.
    TooLarge,
    /// The Base64 text of a frame is not valid.
    InvalidEncoding,
    /// The CRC-32 of a frame does not match its payload.
    InvalidChecksum,
    /// The payload is shorter than its fields, longer than them, or has an
    /// unknown kind or value.
    InvalidMessage,
}

impl core::fmt::Display for Error {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(match self {
            Self::TooLarge => "a field is larger than its limit",
            Self::InvalidEncoding => "the frame is not valid Base64",
            Self::InvalidChecksum => "the frame checksum does not match",
            Self::InvalidMessage => "the frame does not hold a valid message",
        })
    }
}

/// Encode `message` as one frame line, line feed included, into `line`.
///
/// Returns the length of the line.
pub fn encode_frame(message: &Message<'_>, line: &mut [u8; MAXIMUM_LINE]) -> Result<usize, Error> {
    let mut payload = [0; MAXIMUM_PAYLOAD];
    let length = message.encode(&mut payload[..MAXIMUM_PAYLOAD - 4])?;
    let checksum = crc32(&payload[..length]);
    payload[length..length + 4].copy_from_slice(&checksum.to_le_bytes());
    let payload = &payload[..length + 4];

    let prefix = FRAME_PREFIX.len();
    line[..prefix].copy_from_slice(FRAME_PREFIX);
    let encoded = base64::encode(payload, &mut line[prefix..MAXIMUM_LINE - 1])?;
    line[prefix + encoded] = b'\n';
    Ok(prefix + encoded + 1)
}

/// Decode the Base64 text of one frame, without the prefix and the line end,
/// into a message that borrows `payload`.
pub fn decode_frame<'a>(
    text: &[u8],
    payload: &'a mut [u8; MAXIMUM_PAYLOAD],
) -> Result<Message<'a>, Error> {
    let length = base64::decode(text, payload)?;
    if length < 1 + 4 {
        return Err(Error::InvalidMessage);
    }
    let (content, checksum) = payload[..length].split_at(length - 4);
    let checksum = u32::from_le_bytes([checksum[0], checksum[1], checksum[2], checksum[3]]);
    if crc32(content) != checksum {
        return Err(Error::InvalidChecksum);
    }
    Message::decode(&payload[..length - 4])
}

/// What [`LineDecoder::push`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Event<'a> {
    /// Console text or a complete frame. Text ends at a line feed or a frame
    /// prefix. When `frame` is present, `text` is empty.
    Line {
        text: &'a [u8],
        frame: Option<Result<Message<'a>, Error>>,
    },
    /// A line longer than [`MAXIMUM_LINE`]. Its content is lost.
    Overflow,
    /// The [`INTERRUPT`] byte.
    Interrupt,
}

/// Split a byte stream into lines and decode the frames among them.
///
/// The decoder holds one line and one payload, [`MAXIMUM_LINE`] and
/// [`MAXIMUM_PAYLOAD`] bytes. It drops carriage returns at the end of a line.
pub struct LineDecoder {
    line: [u8; MAXIMUM_LINE],
    length: usize,
    overflow: bool,
    in_frame: bool,
    prefix_length: usize,
    payload: [u8; MAXIMUM_PAYLOAD],
}

impl Default for LineDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl LineDecoder {
    pub const fn new() -> Self {
        Self {
            line: [0; MAXIMUM_LINE],
            length: 0,
            overflow: false,
            in_frame: false,
            prefix_length: 0,
            payload: [0; MAXIMUM_PAYLOAD],
        }
    }

    /// Buffered bytes of the current line. Frame prefixes are excluded.
    pub fn partial_line(&self) -> &[u8] {
        &self.line[..self.length]
    }

    /// Add one byte. Returns an event on a line feed, on the `INTERRUPT`
    /// byte, or when a frame prefix ends buffered console text.
    pub fn push(&mut self, byte: u8) -> Option<Event<'_>> {
        if byte == INTERRUPT {
            self.length = 0;
            self.overflow = false;
            self.in_frame = false;
            self.prefix_length = 0;
            return Some(Event::Interrupt);
        }
        if byte == FRAME_PREFIX[self.prefix_length] {
            self.prefix_length += 1;
            if self.prefix_length < FRAME_PREFIX.len() {
                return None;
            }

            // A prefix cannot occur inside Base64. Discard a previous frame
            // candidate and give the new frame the entire buffer.
            let text_length = if self.in_frame || self.overflow {
                0
            } else {
                self.length
            };
            self.in_frame = true;
            self.length = 0;
            self.overflow = false;
            self.prefix_length = 0;
            return (text_length != 0).then(|| Event::Line {
                text: &self.line[..text_length],
                frame: None,
            });
        }

        let prefix_length = core::mem::take(&mut self.prefix_length);
        for &matched in &FRAME_PREFIX[..prefix_length] {
            self.append(matched);
        }
        if byte == FRAME_PREFIX[0] {
            self.prefix_length = 1;
            return None;
        }
        if byte != b'\n' {
            self.append(byte);
            return None;
        }

        let mut end = core::mem::take(&mut self.length);
        let in_frame = core::mem::take(&mut self.in_frame);
        if core::mem::take(&mut self.overflow) {
            return Some(Event::Overflow);
        }
        while end > 0 && self.line[end - 1] == b'\r' {
            end -= 1;
        }
        let line = &self.line[..end];
        if in_frame {
            Some(Event::Line {
                text: b"",
                frame: Some(decode_frame(line, &mut self.payload)),
            })
        } else {
            Some(Event::Line {
                text: line,
                frame: None,
            })
        }
    }

    fn append(&mut self, byte: u8) {
        if self.length < self.line.len() {
            self.line[self.length] = byte;
            self.length += 1;
        } else {
            self.overflow = true;
        }
    }
}

#[cfg(test)]
mod tests;
