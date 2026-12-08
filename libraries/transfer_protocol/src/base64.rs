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

/// Encode `input` into `output`. Returns the number of characters written.
pub fn encode(input: &[u8], output: &mut [u8]) -> Result<usize, Error> {
    let length = encoded_length(input.len());
    if output.len() < length {
        return Err(Error::TooLarge);
    }
    for (chunk, target) in input.chunks(3).zip(output.chunks_mut(4)) {
        let bytes = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let value = u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2]);
        for (index, character) in target.iter_mut().enumerate() {
            *character = if index <= chunk.len() {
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

/// Decode `input` into `output`. Returns the number of bytes written.
///
/// The input length must be a multiple of four. Padding is accepted only at
/// the end, and the unused bits before it must be zero, so that each byte
/// string has exactly one valid encoding.
pub fn decode(input: &[u8], output: &mut [u8]) -> Result<usize, Error> {
    if !input.len().is_multiple_of(4) {
        return Err(Error::InvalidEncoding);
    }
    let mut written = 0;
    let groups = input.len() / 4;
    for (group, chunk) in input.chunks(4).enumerate() {
        let padding = chunk.iter().rev().take_while(|&&byte| byte == b'=').count();
        if padding > 2 || (padding > 0 && group + 1 != groups) {
            return Err(Error::InvalidEncoding);
        }
        let mut accumulator = 0u32;
        for &character in &chunk[..4 - padding] {
            accumulator = accumulator << 6 | value(character).ok_or(Error::InvalidEncoding)?;
        }
        accumulator <<= 6 * padding as u32;
        let count = 3 - padding;
        if (accumulator & ((1 << (8 * padding as u32)) - 1)) != 0 {
            return Err(Error::InvalidEncoding);
        }
        if written + count > output.len() {
            return Err(Error::TooLarge);
        }
        for index in 0..count {
            output[written + index] = (accumulator >> (16 - 8 * index)) as u8;
        }
        written += count;
    }
    Ok(written)
}
