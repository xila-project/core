//! Frames and messages of the Xila device transfer protocol.
//!
//! The protocol copies files to and from a running board and starts
//! executables on it over a byte stream, normally the serial console. The
//! design is in Core decision record 0346.
//!
//! - One frame is one text line: [`FRAME_PREFIX`], the Base64 encoding of the
//!   payload, then a line feed. The payload is a message kind byte, the message
//!   body and a little-endian CRC-32 of the kind and body.
//! - Text before the prefix on a line and lines without the prefix are not
//!   frames. [`LineDecoder`] reports them as text, so log output
//!   and terminal echo on the same console do not break a session.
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
    /// A complete line. `text` is the line, or the part of it before the frame
    /// prefix, without the line end. `frame` is the result of decoding the
    /// rest of the line, or `None` when the line has no frame prefix.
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
            payload: [0; MAXIMUM_PAYLOAD],
        }
    }

    /// Bytes of the current line that no line feed has ended yet.
    pub fn partial_line(&self) -> &[u8] {
        &self.line[..self.length]
    }

    /// Add one byte. Returns an event when the byte ends a line or is the
    /// [`INTERRUPT`] byte.
    pub fn push(&mut self, byte: u8) -> Option<Event<'_>> {
        if byte == INTERRUPT {
            return Some(Event::Interrupt);
        }
        if byte != b'\n' {
            if self.length < self.line.len() {
                self.line[self.length] = byte;
                self.length += 1;
            } else {
                self.overflow = true;
            }
            return None;
        }
        let mut end = self.length;
        let overflow = self.overflow;
        self.length = 0;
        self.overflow = false;
        if overflow {
            return Some(Event::Overflow);
        }
        while end > 0 && self.line[end - 1] == b'\r' {
            end -= 1;
        }
        let line = &self.line[..end];
        let Some(start) = find(line, FRAME_PREFIX) else {
            return Some(Event::Line {
                text: line,
                frame: None,
            });
        };
        let frame = decode_frame(&line[start + FRAME_PREFIX.len()..], &mut self.payload);
        Some(Event::Line {
            text: &line[..start],
            frame: Some(frame),
        })
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests;
