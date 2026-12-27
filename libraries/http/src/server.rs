//! HTTP/1 server framing. The caller owns the connection and all buffers.

use crate::framing::BodyKind;
pub use httparse::{EMPTY_HEADER, Header};

/// Send this before reading a body when the application accepts an expectation.
pub const CONTINUE: &[u8] = b"HTTP/1.1 100 Continue\r\n\r\n";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestError {
    BadRequest,
    HeadersTooLarge,
    ExpectationFailed,
    NotImplemented,
}

impl RequestError {
    /// Send this final response and close. Never reuse the unread input.
    pub fn response(self) -> &'static [u8] {
        match self {
            Self::BadRequest => b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            Self::HeadersTooLarge => b"HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            Self::ExpectationFailed => b"HTTP/1.1 417 Expectation Failed\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            Self::NotImplemented => b"HTTP/1.1 501 Not Implemented\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        }
    }
}

#[derive(Debug)]
pub struct RequestHead<'headers, 'input> {
    /// Offset of the first byte after the blank line.
    pub length: usize,
    pub method: &'input str,
    pub path: &'input str,
    /// Minor version, 0 or 1.
    pub version: u8,
    pub headers: &'headers [Header<'input>],
    /// Use with [crate::framing::BodyDecoder]. Never UntilClose.
    pub body: BodyKind,
    /// Send [CONTINUE] or a final rejection before waiting for the body.
    pub expect_continue: bool,
    /// Reuse is possible only after the complete body has arrived.
    pub keep_alive: bool,
}

impl RequestHead<'_, '_> {
    /// Save this before reusing the input buffer. Clear keep_alive
    /// first if the application will close the connection.
    pub fn response_writer(&self) -> ResponseWriter {
        ResponseWriter {
            version: self.version,
            head: self.method == "HEAD",
            keep_alive: self.keep_alive,
        }
    }
}

/// Parse the accumulated bytes. On Ok(None), append more and try again.
/// The byte limit applies only to the head. The slice bounds the header count.
/// On any error, close the connection after sending [RequestError::response].
pub fn parse_request_head<'headers, 'input>(
    input: &'input [u8],
    limit: usize,
    headers: &'headers mut [Header<'input>],
) -> Result<Option<RequestHead<'headers, 'input>>, RequestError> {
    use RequestError::{BadRequest, ExpectationFailed, HeadersTooLarge, NotImplemented};
    let mut request = httparse::Request::new(headers);
    let length = match request.parse(&input[..input.len().min(limit)]) {
        Ok(httparse::Status::Complete(length)) => length,
        Ok(httparse::Status::Partial) if input.len() < limit => return Ok(None),
        Ok(httparse::Status::Partial) | Err(httparse::Error::TooManyHeaders) => {
            return Err(HeadersTooLarge);
        }
        Err(_) => return Err(BadRequest),
    };
    // httparse also accepts bare line feeds. Require one wire format.
    if input[..length]
        .split_inclusive(|&byte| byte == b'\n')
        .any(|line| !line.ends_with(b"\r\n"))
    {
        return Err(BadRequest);
    }
    let method = request.method.ok_or(BadRequest)?;
    let path = request.path.ok_or(BadRequest)?;
    let version = request.version.ok_or(BadRequest)?;
    let mut host = false;
    let mut content_length = None;
    let mut chunked = false;
    let mut expect_continue = false;
    let mut keep_alive = version == 1;
    let mut close = false;
    for header in request.headers.iter() {
        let value = header.value;
        if header.name.eq_ignore_ascii_case("Host") {
            if host
                || value.is_empty()
                || value
                    .iter()
                    .any(|&byte| matches!(byte, b' ' | b'\t' | b','))
            {
                return Err(BadRequest);
            }
            host = true;
        } else if header.name.eq_ignore_ascii_case("Content-Length") {
            // Reject repeated fields and lists, including identical lengths.
            if content_length.is_some() || value.is_empty() {
                return Err(BadRequest);
            }
            let length = value.iter().try_fold(0u64, |length, &byte| {
                let digit = byte.wrapping_sub(b'0');
                if digit > 9 {
                    return None;
                }
                length.checked_mul(10)?.checked_add(u64::from(digit))
            });
            content_length = Some(length.ok_or(BadRequest)?);
        } else if header.name.eq_ignore_ascii_case("Transfer-Encoding") {
            if version == 0 || chunked || !value.eq_ignore_ascii_case(b"chunked") {
                return Err(BadRequest);
            }
            chunked = true;
        } else if header.name.eq_ignore_ascii_case("Expect") {
            if !value.eq_ignore_ascii_case(b"100-continue") {
                return Err(ExpectationFailed);
            }
            expect_continue = version == 1;
        } else if header.name.eq_ignore_ascii_case("Connection") {
            for token in value.split(|&byte| byte == b',') {
                let token = token.trim_ascii();
                close |= token.eq_ignore_ascii_case(b"close");
                keep_alive |= token.eq_ignore_ascii_case(b"keep-alive");
            }
        }
    }
    if (version == 1 && !host) || (chunked && content_length.is_some()) {
        return Err(BadRequest);
    }
    if method == "CONNECT" {
        return Err(NotImplemented);
    }
    let body = match (chunked, content_length) {
        (true, _) => BodyKind::Chunked,
        (false, None | Some(0)) => BodyKind::Empty,
        (false, Some(length)) => BodyKind::Length(length),
    };
    Ok(Some(RequestHead {
        length,
        method,
        path,
        version,
        headers: request.headers,
        body,
        expect_continue: expect_continue && body != BodyKind::Empty,
        // BodyDecoder discards bytes after the last chunk (Core #1289).
        keep_alive: keep_alive && !close && !chunked,
    }))
}

#[derive(Debug, Eq, PartialEq)]
pub enum ResponseError {
    InvalidStatus,
    InvalidHeader,
    BufferTooSmall,
}

/// Connection and method information retained after parsing.
pub struct ResponseWriter {
    version: u8,
    head: bool,
    keep_alive: bool,
}

/// Send the two slices in order. Neither slice needs a copy.
#[derive(Debug)]
pub struct Response<'output, 'body> {
    pub head: &'output [u8],
    pub body: &'body [u8],
}

/// A response head whose body the caller sends in parts.
#[derive(Debug)]
pub struct ResponseHead<'output> {
    pub bytes: &'output [u8],
    /// Send exactly the declared length after the head if true, and nothing if false.
    pub has_body: bool,
}

impl ResponseWriter {
    /// Write a final response head and return it with the body to send. Supply the GET
    /// representation for HEAD. On error, discard the contents of the output buffer.
    pub fn write<'output, 'body>(
        self,
        output: &'output mut [u8],
        status: u16,
        headers: &[Header<'_>],
        body: &'body [u8],
    ) -> Result<Response<'output, 'body>, ResponseError> {
        let head = self.write_head(output, status, headers, body.len() as u64)?;
        Ok(Response {
            head: head.bytes,
            body: if head.has_body { body } else { &[] },
        })
    }

    /// Write a final response head for a body of `length` bytes that the caller sends in
    /// parts. Supply the length of the GET representation for HEAD. If the caller cannot
    /// send the declared length, it must close the connection. On error, discard the
    /// contents of the output buffer.
    pub fn write_head<'output>(
        self,
        output: &'output mut [u8],
        status: u16,
        headers: &[Header<'_>],
        length: u64,
    ) -> Result<ResponseHead<'output>, ResponseError> {
        use crate::{add_line, add_line_iterator};
        use ResponseError::{BufferTooSmall, InvalidHeader, InvalidStatus};
        if !(200..=599).contains(&status) {
            return Err(InvalidStatus);
        }
        let version = if self.version == 1 {
            b"HTTP/1.1 "
        } else {
            b"HTTP/1.0 "
        };
        let mut digits = [0; u64::MAX.ilog10() as usize + 1];
        let mut position = add_line_iterator(
            output,
            0,
            [
                version.as_slice(),
                decimal(status.into(), &mut digits),
                b" ",
            ]
            .into_iter(),
        )
        .ok_or(BufferTooSmall)?;
        for Header { name, value } in headers {
            if name.is_empty()
                || !name.bytes().all(|byte| {
                    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_\x60|~".contains(&byte)
                })
                || [
                    "Content-Length",
                    "Transfer-Encoding",
                    "Connection",
                    "Trailer",
                    "Upgrade",
                ]
                .iter()
                .any(|field| name.eq_ignore_ascii_case(field))
                || value
                    .iter()
                    .any(|&byte| byte.is_ascii_control() && byte != b'\t')
            {
                return Err(InvalidHeader);
            }
            position = add_line_iterator(
                output,
                position,
                [name.as_bytes(), b": ", value].into_iter(),
            )
            .ok_or(BufferTooSmall)?;
        }
        if !matches!(status, 204 | 304) {
            let length = if status == 205 { 0 } else { length };
            position = add_line_iterator(
                output,
                position,
                [b"Content-Length: ".as_slice(), decimal(length, &mut digits)].into_iter(),
            )
            .ok_or(BufferTooSmall)?;
        }
        if !self.keep_alive {
            position = add_line(output, position, b"Connection: close").ok_or(BufferTooSmall)?;
        } else if self.version == 0 {
            position =
                add_line(output, position, b"Connection: keep-alive").ok_or(BufferTooSmall)?;
        }
        position = add_line(output, position, b"").ok_or(BufferTooSmall)?;
        Ok(ResponseHead {
            bytes: &output[..position],
            has_body: !self.head && !matches!(status, 204 | 205 | 304),
        })
    }
}

fn decimal(mut value: u64, digits: &mut [u8]) -> &[u8] {
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return &digits[start..];
        }
    }
}
