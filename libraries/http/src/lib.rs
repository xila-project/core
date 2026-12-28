#![warn(unreachable_pub, clippy::wildcard_imports)]
#![no_std]

pub mod framing;
mod request;
mod response;
#[cfg(feature = "server")]
pub mod server;
mod url;

pub use request::{HttpRequestBuilder, HttpRequestParser};
pub use response::HttpResponseParser;
pub use url::Url;

pub const LINE_ENDING: &str = "\r\n";
pub const HEADER_SEPARATOR: &str = ": ";

pub fn add_line(buffer: &mut [u8], position: usize, line: &[u8]) -> Option<usize> {
    let destination_buffer = buffer.get_mut(position..position + line.len())?;
    destination_buffer.copy_from_slice(line);
    let mut new_position = position + line.len();

    // Add line ending
    let line_ending = LINE_ENDING.as_bytes();
    let destination_buffer = buffer.get_mut(new_position..new_position + line_ending.len())?;
    destination_buffer.copy_from_slice(line_ending);
    new_position += line_ending.len();

    Some(new_position)
}

pub fn add_line_iterator<'a, I>(buffer: &mut [u8], mut position: usize, iter: I) -> Option<usize>
where
    I: Iterator<Item = &'a [u8]>,
{
    for part in iter {
        let part_length = part.len();

        let destination_buffer = buffer.get_mut(position..position + part_length)?;
        destination_buffer.copy_from_slice(part);
        position += part_length;
    }

    // Add line ending
    let line_ending = LINE_ENDING.as_bytes();
    let destination_buffer = buffer.get_mut(position..position + line_ending.len())?;
    destination_buffer.copy_from_slice(line_ending);
    position += line_ending.len();

    Some(position)
}

pub fn parse_header(buffer: &[u8]) -> Option<(&str, &str)> {
    let mut parts = buffer.splitn(2, |&b| b == b':');

    let name = parts.next()?;
    let value = parts.next()?;

    let name = core::str::from_utf8(name).ok()?.trim();
    let value = core::str::from_utf8(value).ok()?.trim();

    Some((name, value))
}

pub fn split_lines(buffer: &[u8]) -> impl Iterator<Item = &[u8]> + '_ + Clone {
    buffer.split(|&b| b == b'\n').map(|line| {
        if line.ends_with(b"\r") {
            &line[..line.len() - 1]
        } else {
            line
        }
    })
}

pub fn get_body(buffer: &[u8]) -> Option<&[u8]> {
    let mut position = 0;
    for line in buffer.split_inclusive(|b| *b == b'\n') {
        position += line.len();
        if line == b"\r\n" || line == b"\n" {
            return buffer.get(position..);
        }
    }
    None
}
