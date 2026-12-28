//! Frames and messages of the Xila console protocol.
//!
//! The protocol carries control, sign-in, file transfer and debugging messages
//! over a byte stream, normally the serial console. The design is in Core
//! decision records 0370 and 0469.
//!
//! - One frame is one text line: [`FRAME_PREFIX`], the Base64 encoding of the
//!   payload, then a line feed. The payload is a number, a message kind byte,
//!   the message body and a little-endian CRC-32 of the bytes before it.
//! - The host gives each request a new number, and each answer has the number of
//!   its request. See [`Frame`].
//! - [`LineDecoder`] reports console text and starts a fresh frame at each
//!   prefix, so text on the same line does not consume frame buffer space.
//! - The crate does not allocate and has no dependency. Every buffer has a
//!   fixed size. Encoding and decoding reuse one [`MAXIMUM_LINE`]-byte buffer
//!   per direction.

#![no_std]

mod base64;
mod crc;
#[cfg(feature = "debugging")]
pub mod debugging;
mod message;
pub mod property;

pub use crc::crc32;
pub use message::{
    EntryKind, FailureCode, HashAlgorithm, Message, Password, Services, SessionState,
};

/// Protocol version that this crate implements.
pub const VERSION: u8 = 5;

/// Select the highest protocol version supported by both ranges.
///
/// Returns [`None`] when the ranges do not overlap or when either range has a
/// minimum greater than its maximum.
pub const fn select_version(
    first_minimum: u8,
    first_maximum: u8,
    second_minimum: u8,
    second_maximum: u8,
) -> Option<u8> {
    if first_minimum > first_maximum || second_minimum > second_maximum {
        return None;
    }
    let minimum = if first_minimum > second_minimum {
        first_minimum
    } else {
        second_minimum
    };
    let maximum = if first_maximum < second_maximum {
        first_maximum
    } else {
        second_maximum
    };
    if minimum <= maximum {
        Some(maximum)
    } else {
        None
    }
}

/// Characters that start a frame on a line.
pub const FRAME_PREFIX: &[u8] = b"~XC";

/// Number of a message that is not an answer to a request, for example the
/// [`Message::Welcome`] of a responder that starts. A request has another number.
pub const NO_REQUEST: u8 = 0;

/// Byte that ends a session when the responder receives it (Control+C).
pub const INTERRUPT: u8 = 0x03;

/// Largest number of file bytes in one [`Message::WriteData`] or [`Message::Data`].
///
/// With its length, a [`Message::WriteData`] is as large as the largest
/// [`Message::Run`], so it does not increase [`MAXIMUM_LINE`].
pub const MAXIMUM_DATA: usize = MAXIMUM_BODY - 2;

/// Largest user name, in bytes. It is the limit of a new account
/// (`users::names::MAXIMUM_USER_NAME_LENGTH`).
pub const MAXIMUM_USER_NAME: usize = 32;

/// Largest password, in bytes. It is the limit of the login in the shell.
pub const MAXIMUM_PASSWORD: usize = 256;

/// Largest path, in bytes.
pub const MAXIMUM_PATH: usize = 255;

/// Largest argument list of [`Message::Run`], in bytes.
pub const MAXIMUM_ARGUMENTS: usize = 255;

/// Largest failure, entry name or property text, in bytes.
pub const MAXIMUM_TEXT: usize = 255;

/// Largest message body. [`Message::Run`] is the largest message: a path and
/// an argument list, each with a two-byte length.
pub const MAXIMUM_BODY: usize = 2 + MAXIMUM_PATH + 2 + MAXIMUM_ARGUMENTS;

/// Largest payload: number, kind, body and CRC-32.
pub const MAXIMUM_PAYLOAD: usize = 1 + 1 + MAXIMUM_BODY + 4;

/// Largest frame line, line feed included.
pub const MAXIMUM_LINE: usize = FRAME_PREFIX.len() + base64::encoded_length(MAXIMUM_PAYLOAD) + 1;

/// Error of frame encoding or decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A field is larger than its limit, or the output buffer is too small.
    TooLarge,
    /// The Base64 text of a frame is not valid, or it is too long.
    InvalidEncoding,
    /// The CRC-32 of a frame does not match its payload, or the payload is too
    /// short to have one.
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

/// A frame with a correct checksum.
///
/// The host gives each request the number after the one before, and never
/// [`NO_REQUEST`]. Each frame of the answer has the same number, so the host
/// ignores a late answer to another request. A host that gets no answer can send
/// the same frame again. A responder that receives the number of the last request
/// again does not do this request again: it sends only the last frame of its
/// answer. [`Message::Hello`] has no such rule, because it can come from a new
/// host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub number: u8,
    /// An error is a message that this version does not have. The responder
    /// answers it with [`FailureCode::InvalidRequest`], so that the host does not
    /// wait. It does not answer a damaged frame.
    pub message: Result<Message<'a>, Error>,
}

/// Encode `message` as one frame line, line feed included, into `line`.
///
/// Returns the length of the line. An error erases the line, because it can
/// have a part of the credentials.
pub fn encode_frame(
    number: u8,
    message: &Message<'_>,
    line: &mut [u8; MAXIMUM_LINE],
) -> Result<usize, Error> {
    let result = encode_line(number, message, line);
    if result.is_err() {
        erase(line);
    }
    result
}

fn encode_line(
    number: u8,
    message: &Message<'_>,
    line: &mut [u8; MAXIMUM_LINE],
) -> Result<usize, Error> {
    let prefix = FRAME_PREFIX.len();
    let buffer = &mut line[prefix..MAXIMUM_LINE - 1];
    buffer[0] = number;
    let length = 1 + message.encode(&mut buffer[1..MAXIMUM_PAYLOAD - 4])?;
    let checksum = crc32(&buffer[..length]);
    buffer[length..length + 4].copy_from_slice(&checksum.to_le_bytes());
    let encoded = base64::encode(buffer, length + 4)?;
    line[..prefix].copy_from_slice(FRAME_PREFIX);
    line[prefix + encoded] = b'\n';
    Ok(prefix + encoded + 1)
}

/// Decode the Base64 text of one frame in place, without the prefix and the
/// line end. The message borrows the decoded bytes.
///
/// An error is a damaged frame, or text that is not a frame.
pub fn decode_frame(text: &mut [u8]) -> Result<Frame<'_>, Error> {
    if text.len() > base64::encoded_length(MAXIMUM_PAYLOAD) {
        return Err(Error::InvalidEncoding);
    }
    let length = base64::decode(text)?;
    if length < 1 + 1 + 4 {
        return Err(Error::InvalidChecksum);
    }
    let (content, checksum) = text[..length].split_at(length - 4);
    let checksum = u32::from_le_bytes([checksum[0], checksum[1], checksum[2], checksum[3]]);
    if crc32(content) != checksum {
        return Err(Error::InvalidChecksum);
    }
    Ok(Frame {
        number: content[0],
        message: Message::decode(&content[1..]),
    })
}

/// Overwrite a buffer that can have a part of a [`Password`].
pub fn erase(buffer: &mut [u8]) {
    for byte in buffer {
        // SAFETY: The reference is exclusive, valid and aligned. The compiler does
        // not remove a volatile write, also when nothing reads the buffer again.
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
}

/// What [`LineDecoder::push`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Event<'a> {
    /// Console text or a complete frame. Text ends at a line feed or a frame
    /// prefix. When `frame` is present, `text` is empty.
    Line {
        text: &'a [u8],
        frame: Option<Result<Frame<'a>, Error>>,
    },
    /// A line longer than [`MAXIMUM_LINE`]. Its content is lost.
    Overflow,
    /// The [`INTERRUPT`] byte.
    Interrupt,
}

/// Split a byte stream into lines and decode the frames among them.
///
/// The decoder holds one [`MAXIMUM_LINE`]-byte buffer. It drops carriage
/// returns at the end of a line and decodes Base64 in place.
///
/// It erases the buffer when a line is lost and when it is dropped. An event with
/// a frame borrows the buffer, so the caller erases it after the use: see
/// [`Self::erase`].
pub struct LineDecoder {
    line: [u8; MAXIMUM_LINE],
    length: usize,
    overflow: bool,
    in_frame: bool,
    prefix_length: usize,
}

impl Default for LineDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LineDecoder {
    fn drop(&mut self) {
        self.erase();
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
        }
    }

    /// Buffered bytes of the current line. Frame prefixes are excluded.
    pub fn partial_line(&self) -> &[u8] {
        &self.line[..self.length]
    }

    /// Overwrite the buffer and start a new line.
    ///
    /// The buffer keeps the bytes of the last frame. Call this after a frame
    /// that can hold a [`Password`], also when the frame is damaged.
    pub fn erase(&mut self) {
        erase(&mut self.line);
        self.length = 0;
        self.overflow = false;
        self.in_frame = false;
        self.prefix_length = 0;
    }

    /// Add one byte. Returns an event on a line feed, on the `INTERRUPT`
    /// byte, or when a frame prefix ends buffered console text.
    pub fn push(&mut self, byte: u8) -> Option<Event<'_>> {
        if byte == INTERRUPT {
            self.erase();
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
                self.erase();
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

        if self.overflow {
            self.erase();
            return Some(Event::Overflow);
        }
        let mut end = core::mem::take(&mut self.length);
        let in_frame = core::mem::take(&mut self.in_frame);
        while end > 0 && self.line[end - 1] == b'\r' {
            end -= 1;
        }
        if in_frame {
            Some(Event::Line {
                text: b"",
                frame: Some(decode_frame(&mut self.line[..end])),
            })
        } else {
            Some(Event::Line {
                text: &self.line[..end],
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
