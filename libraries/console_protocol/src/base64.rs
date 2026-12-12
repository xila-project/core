//! Standard Base64 with padding (RFC 4648, section 4).
//!
//! A frame uses printable characters only, so a terminal line discipline,
//! flow control or a shell does not change or act on its bytes.

use crate::Error;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Length of the Base64 text of `length` bytes.
pub const fn encoded_length(length: usize) -> usize {
    length.div_ceil(3) * 4
}

/// Expand the first `input_length` bytes of `buffer` into Base64 in place.
pub fn encode(buffer: &mut [u8], input_length: usize) -> Result<usize, Error> {
    let length = encoded_length(input_length);
    if buffer.len() < length {
        return Err(Error::TooLarge);
    }

    // Work back from the end so each group expands into already read bytes.
    for group in (0..input_length.div_ceil(3)).rev() {
        let start = 3 * group;
        let chunk = &buffer[start..input_length.min(start + 3)];
        let count = chunk.len();
        let value = u32::from(chunk[0]) << 16
            | u32::from(chunk.get(1).copied().unwrap_or(0)) << 8
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for (index, character) in buffer[4 * group..4 * group + 4].iter_mut().enumerate() {
            *character = if index <= count {
                ALPHABET[(value >> (18 - 6 * index)) as usize & 0x3F]
            } else {
                b'='
            };
        }
    }
    Ok(length)
}

fn value(character: u8) -> Option<u32> {
    Some(u32::from(match character {
        b'A'..=b'Z' => character - b'A',
        b'a'..=b'z' => character - b'a' + 26,
        b'0'..=b'9' => character - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    }))
}

/// Decode `buffer` in place. Returns the number of bytes at its start.
///
/// The input length must be a multiple of four. Padding is accepted only at
/// the end, and the unused bits before it must be zero, so that each byte
/// string has exactly one valid encoding.
pub fn decode(buffer: &mut [u8]) -> Result<usize, Error> {
    if !buffer.len().is_multiple_of(4) {
        return Err(Error::InvalidEncoding);
    }
    let mut written = 0;
    let groups = buffer.len() / 4;
    for group in 0..groups {
        let chunk = &buffer[4 * group..4 * group + 4];
        let padding = chunk.iter().rev().take_while(|&&byte| byte == b'=').count();
        if padding > 2 || (padding > 0 && group + 1 != groups) {
            return Err(Error::InvalidEncoding);
        }
        let mut accumulator = 0u32;
        for &character in &chunk[..4 - padding] {
            accumulator = accumulator << 6 | value(character).ok_or(Error::InvalidEncoding)?;
        }
        accumulator <<= 6 * padding;
        let count = 3 - padding;
        if (accumulator & ((1 << (8 * padding)) - 1)) != 0 {
            return Err(Error::InvalidEncoding);
        }
        for index in 0..count {
            buffer[written + index] = (accumulator >> (16 - 8 * index)) as u8;
        }
        written += count;
    }
    Ok(written)
}
