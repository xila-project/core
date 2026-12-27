#![cfg(feature = "server")]

use xila_http::{
    framing::{BodyDecoder, BodyKind},
    server::{EMPTY_HEADER, Header, RequestError, ResponseError, parse_request_head},
};

const REQUEST: &[u8] = b"POST /status?q HTTP/1.1\r\nHost: board\r\nContent-Length: 3\r\n\r\n";

#[test]
fn fragmented_head_fits_exactly_and_leaves_the_body() {
    let mut headers = [EMPTY_HEADER; 2];
    for end in 0..REQUEST.len() {
        assert!(
            parse_request_head(&REQUEST[..end], REQUEST.len(), &mut headers)
                .unwrap()
                .is_none()
        );
    }
    let input = [REQUEST, b"abc"].concat();
    let head = parse_request_head(&input, REQUEST.len(), &mut headers)
        .unwrap()
        .unwrap();
    assert_eq!(
        (head.method, head.path, head.version),
        ("POST", "/status?q", 1)
    );
    assert_eq!(head.headers[0].value, b"board");
    assert_eq!(head.length, REQUEST.len());
    assert_eq!(head.body, BodyKind::Length(3));
    assert!(head.keep_alive);
}

#[test]
fn byte_and_header_limits_return_431() {
    for (limit, count) in [(REQUEST.len() - 1, 2), (REQUEST.len(), 1)] {
        let error =
            parse_request_head(REQUEST, limit, &mut [EMPTY_HEADER; 2][..count]).unwrap_err();
        assert_eq!(error, RequestError::HeadersTooLarge);
        assert!(error.response().starts_with(b"HTTP/1.1 431 "));
    }
}

fn request_error(input: &[u8]) -> RequestError {
    parse_request_head(input, 512, &mut [EMPTY_HEADER; 8]).unwrap_err()
}

#[test]
fn rejects_ambiguous_or_invalid_framing() {
    for fields in [
        "Content-Length: 1\r\nContent-Length: 2",
        "Content-Length: 1\r\ncontent-length: 1",
        "Content-Length: 1, 2",
        "Content-Length: 1\r\nTransfer-Encoding: chunked",
        "transfer-encoding: chunked\r\nCONTENT-LENGTH: 0",
        "Content-Length: -1",
        "Content-Length: +2",
        "Content-Length: 1x",
        "Content-Length:",
        "Content-Length: 18446744073709551616",
        "Transfer-Encoding: gzip",
        "Transfer-Encoding: chunked, chunked",
        "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked",
        "Content-Length : 1",
        "Host: other",
    ] {
        let wire = format!("POST / HTTP/1.1\r\nHost: board\r\n{fields}\r\n\r\n");
        assert_eq!(
            request_error(wire.as_bytes()),
            RequestError::BadRequest,
            "{fields}"
        );
    }
    for wire in [
        b"GET / HTTP/1.1\r\n\r\n".as_slice(),
        b"GET / HTTP/1.1\r\nHost:\r\n\r\n",
        b"GET / HTTP/1.1\nHost: board\n\n",
        b"POST / HTTP/1.1\r\nHost: board\nX: a\r\n\r\n",
        b"POST / HTTP/1.1\r\nHost: board\r\nX: a\rContent-Length: 5\r\n\r\n",
        b"POST / HTTP/1.1\r\nHost: board\r\nContent-Length:\r\n 5\r\n\r\n",
        b"POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n",
    ] {
        assert_eq!(request_error(wire), RequestError::BadRequest);
    }
    assert_eq!(
        request_error(b"CONNECT host:80 HTTP/1.0\r\n\r\n"),
        RequestError::NotImplemented
    );
}

#[test]
fn expect_continue_and_chunked_upload() {
    let wire = b"POST / HTTP/1.1\r\nHost: board\r\nTransfer-Encoding: Chunked\r\nExpect: 100-Continue\r\n\r\n";
    let mut headers = [EMPTY_HEADER; 3];
    let request = parse_request_head(wire, 512, &mut headers)
        .unwrap()
        .unwrap();
    assert!(request.expect_continue);
    assert_eq!(
        xila_http::server::CONTINUE,
        b"HTTP/1.1 100 Continue\r\n\r\n"
    );
    assert_eq!(request.body, BodyKind::Chunked);
    assert!(!request.keep_alive);
    let mut decoder = BodyDecoder::new(request.body);
    let mut body = *b"3\r\nabc\r\n0\r\n\r\n";
    assert_eq!(decoder.decode(&mut body).unwrap(), 3);
    assert_eq!(&body[..3], b"abc");
    decoder.finish().unwrap();
    assert_eq!(
        request_error(b"POST / HTTP/1.1\r\nHost: board\r\nExpect: other\r\n\r\n"),
        RequestError::ExpectationFailed
    );
    for wire in [
        b"GET / HTTP/1.1\r\nHost: board\r\nExpect: 100-continue\r\n\r\n".as_slice(),
        b"POST / HTTP/1.0\r\nExpect: 100-continue\r\nContent-Length: 3\r\n\r\n",
    ] {
        assert!(
            !parse_request_head(wire, 512, &mut headers)
                .unwrap()
                .unwrap()
                .expect_continue
        );
    }
}

#[test]
fn persistence_depends_on_version_and_all_connection_tokens() {
    for (version, fields, persistent, expected) in [
        (0, "", false, "Connection: close\r\n"),
        (
            0,
            "Connection: keep-alive\r\n",
            true,
            "Connection: keep-alive\r\n",
        ),
        (
            0,
            "Connection: close, Keep-Alive\r\n",
            false,
            "Connection: close\r\n",
        ),
        (1, "", true, ""),
        (1, "Connection: keep-alive\r\n", true, ""),
        (
            1,
            "Connection: foo, CLOSE\r\nConnection: keep-alive\r\n",
            false,
            "Connection: close\r\n",
        ),
    ] {
        let wire = format!("GET / HTTP/1.{version}\r\nHost: board\r\n{fields}\r\n");
        let mut headers = [EMPTY_HEADER; 3];
        let request = parse_request_head(wire.as_bytes(), 512, &mut headers)
            .unwrap()
            .unwrap();
        assert_eq!(request.keep_alive, persistent);
        let mut output = [0; 128];
        let response = request
            .response_writer()
            .write(&mut output, 200, &[], b"yes")
            .unwrap();
        let expected = format!("HTTP/1.{version} 200 \r\nContent-Length: 3\r\n{expected}\r\n");
        assert_eq!(response.head, expected.as_bytes());
        assert_eq!(response.body, b"yes");
    }
}

#[test]
fn writer_rejects_splitting_and_reserved_fields() {
    let mut headers = [EMPTY_HEADER; 2];
    let head = parse_request_head(REQUEST, 512, &mut headers)
        .unwrap()
        .unwrap();
    let mut output = [0; 128];
    for (name, value) in [
        ("X", b"value\r\nInjected: true".as_slice()),
        ("X", b"value\n"),
        ("X", b"value\r"),
        ("X", b"value\0"),
        ("X\r\nInjected", b"value"),
        ("X:", b"value"),
        ("", b""),
        ("Content-Length", b"9"),
        ("transfer-encoding", b"chunked"),
        ("Connection", b"keep-alive"),
    ] {
        let error = head
            .response_writer()
            .write(&mut output, 200, &[Header { name, value }], b"")
            .unwrap_err();
        assert_eq!(error, ResponseError::InvalidHeader);
    }
    assert_eq!(
        head.response_writer()
            .write(&mut output, 101, &[], b"")
            .unwrap_err(),
        ResponseError::InvalidStatus
    );
    assert_eq!(
        head.response_writer()
            .write(&mut output[..12], 200, &[], b"")
            .unwrap_err(),
        ResponseError::BufferTooSmall
    );
    for status in [204, 205, 304] {
        let response = head
            .response_writer()
            .write(&mut output, status, &[], b"ignored")
            .unwrap();
        assert!(response.body.is_empty());
        assert_eq!(
            str::from_utf8(response.head)
                .unwrap()
                .contains("Content-Length: 0"),
            status == 205
        );
    }
}

#[test]
fn a_head_without_the_body_declares_a_64_bit_length() {
    let mut output = [0; 128];
    for (method, status, length, declared, has_body) in [
        ("GET", 200, 1 << 32, Some("4294967296"), true),
        ("GET", 200, u64::MAX, Some("18446744073709551615"), true),
        ("GET", 200, 0, Some("0"), true),
        ("HEAD", 200, u64::MAX, Some("18446744073709551615"), false),
        ("GET", 205, 1 << 32, Some("0"), false),
        ("GET", 304, 1 << 32, None, false),
    ] {
        let request = format!("{method} / HTTP/1.1\r\nHost: board\r\n\r\n");
        let mut headers = [EMPTY_HEADER; 1];
        let head = parse_request_head(request.as_bytes(), 512, &mut headers)
            .unwrap()
            .unwrap()
            .response_writer()
            .write_head(&mut output, status, &[], length)
            .unwrap();
        let field = declared.map_or(String::new(), |length| {
            format!("Content-Length: {length}\r\n")
        });
        assert_eq!(
            str::from_utf8(head.bytes).unwrap(),
            format!("HTTP/1.1 {status} \r\n{field}\r\n")
        );
        assert_eq!(head.has_body, has_body);
    }
}

#[test]
fn serve_two_requests_from_one_memory_stream() {
    use std::io::{BufRead, Cursor, Write};

    let mut input = Cursor::new(
        [
            REQUEST,
            b"abcHEAD / HTTP/1.1\r\nHost: board\r\nConnection: close\r\n\r\n",
        ]
        .concat(),
    );
    let mut output = Vec::new();
    loop {
        let mut headers = [EMPTY_HEADER; 2];
        let bytes = input.fill_buf().unwrap();
        let request = parse_request_head(bytes, 512, &mut headers)
            .unwrap()
            .unwrap();
        let length = match request.body {
            BodyKind::Empty => 0,
            BodyKind::Length(length) => usize::try_from(length).unwrap(),
            _ => panic!(),
        };
        let consumed = request.length + length;
        assert!(consumed <= bytes.len());
        let mut buffer = [0; 128];
        let fields = [Header {
            name: "Content-Type",
            value: b"text/plain",
        }];
        let response = request
            .response_writer()
            .write(&mut buffer, 200, &fields, b"ok")
            .unwrap();
        output.write_all(response.head).unwrap();
        output.write_all(response.body).unwrap();
        let keep_alive = request.keep_alive;
        input.consume(consumed);
        if !keep_alive {
            break;
        }
    }
    assert!(input.fill_buf().unwrap().is_empty());
    assert_eq!(output, b"HTTP/1.1 200 \r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 200 \r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\n");
}
