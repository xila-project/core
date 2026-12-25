use crate::{
    EntryKind, Error, Event, FailureCode, HashAlgorithm, LineDecoder, MAXIMUM_ARGUMENTS,
    MAXIMUM_DATA, MAXIMUM_LINE, MAXIMUM_PATH, Message, Services, VERSION, base64, crc32,
    decode_frame, encode_frame, select_version,
};

fn feed<'d>(decoder: &'d mut LineDecoder, bytes: &[u8]) -> Option<Event<'d>> {
    let (last, head) = bytes.split_last().unwrap();
    for &byte in head {
        assert!(decoder.push(byte).is_none(), "an event before the line end");
    }
    decoder.push(*last)
}

fn round_trip(message: Message<'_>) {
    let mut line = [0; MAXIMUM_LINE];
    let length = encode_frame(&message, &mut line).unwrap();
    assert!(
        line[..length]
            .iter()
            .all(|byte| byte.is_ascii_graphic() || *byte == b'\n')
    );
    let mut decoder = LineDecoder::new();
    let event = feed(&mut decoder, &line[..length]).unwrap();
    assert_eq!(
        event,
        Event::Line {
            text: b"",
            frame: Some(Ok(message))
        }
    );
}

#[test]
fn crc32_matches_the_reference_check_value() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
}

#[test]
fn base64_matches_the_reference_vectors() {
    let vectors: [(&[u8], &[u8]); 7] = [
        (b"", b""),
        (b"f", b"Zg=="),
        (b"fo", b"Zm8="),
        (b"foo", b"Zm9v"),
        (b"foob", b"Zm9vYg=="),
        (b"fooba", b"Zm9vYmE="),
        (b"foobar", b"Zm9vYmFy"),
    ];
    for (plain, encoded) in vectors {
        let mut output = [0; 16];
        output[..plain.len()].copy_from_slice(plain);
        let length = base64::encode(&mut output, plain.len()).unwrap();
        assert_eq!(&output[..length], encoded);
        let length = base64::decode(&mut output[..length]).unwrap();
        assert_eq!(&output[..length], plain);
    }
}

#[test]
fn base64_rejects_non_canonical_and_malformed_text() {
    let mut output = [0; 16];
    for text in [&b"Zg="[..], b"Zh==", b"Z===", b"Zg==Zg==", b"Zm9*", b"===="] {
        output[..text.len()].copy_from_slice(text);
        assert_eq!(
            base64::decode(&mut output[..text.len()]),
            Err(Error::InvalidEncoding),
            "{text:?}"
        );
    }
    assert_eq!(base64::encode(&mut output[..3], 3), Err(Error::TooLarge));
}

#[test]
fn every_message_survives_a_round_trip() {
    let data = [0xA5; MAXIMUM_DATA];
    let path = core::str::from_utf8(&[b'a'; MAXIMUM_PATH]).unwrap();
    let arguments = core::str::from_utf8(&[b'b'; MAXIMUM_ARGUMENTS]).unwrap();
    for message in [
        Message::Hello {
            minimum_version: VERSION,
            maximum_version: VERSION,
        },
        Message::Statistics { path: "/" },
        Message::List { path: "/users" },
        Message::Read { path: "/a" },
        Message::WriteBegin {
            path,
            size: u64::MAX,
            mode: Some(0o777),
        },
        Message::WriteBegin {
            path,
            size: 0,
            mode: None,
        },
        Message::WriteData { data: &data },
        Message::WriteData { data: &[] },
        Message::WriteEnd {
            algorithm: HashAlgorithm::Sha256,
            digest: [7; 32],
        },
        Message::Remove { path: "/a" },
        Message::Run { path, arguments },
        Message::End,
        Message::Welcome {
            version: VERSION,
            privileged: true,
            maximum_data: MAXIMUM_DATA as u16,
            services: Services {
                file_transfer: true,
                debugging: false,
            },
        },
        Message::Done,
        Message::Failure {
            code: FailureCode::DigestMismatch,
            text: "digest",
        },
        Message::FileStatistics {
            kind: EntryKind::Directory,
            size: 0,
        },
        Message::Entry {
            kind: EntryKind::SymbolicLink,
            size: 12,
            name: "name",
        },
        Message::Data { data: &data },
        Message::DataEnd {
            algorithm: HashAlgorithm::Sha256,
            digest: [9; 32],
        },
        Message::Exited { status: -1 },
        Message::UnsupportedVersion {
            minimum_version: 2,
            maximum_version: VERSION,
        },
    ] {
        round_trip(message);
    }
}

#[test]
fn the_largest_frame_fits_the_line_limit() {
    let path = core::str::from_utf8(&[b'a'; MAXIMUM_PATH]).unwrap();
    let arguments = core::str::from_utf8(&[b'b'; MAXIMUM_ARGUMENTS]).unwrap();
    let mut line = [0; MAXIMUM_LINE];
    let length = encode_frame(&Message::Run { path, arguments }, &mut line).unwrap();
    assert_eq!(length, MAXIMUM_LINE);
}

#[test]
fn fields_over_their_limit_are_rejected() {
    let mut line = [0; MAXIMUM_LINE];
    let data = [0; MAXIMUM_DATA + 1];
    assert_eq!(
        encode_frame(&Message::WriteData { data: &data }, &mut line),
        Err(Error::TooLarge)
    );
    // A declared length over the limit, with the bytes present.
    let mut body = [0u8; 3 + MAXIMUM_DATA + 1];
    body[0] = 0x06;
    body[1..3].copy_from_slice(&((MAXIMUM_DATA + 1) as u16).to_le_bytes());
    assert_eq!(Message::decode(&body), Err(Error::TooLarge));
}

#[test]
fn select_version_picks_the_highest_common_version() {
    assert_eq!(select_version(4, 4, 4, 4), Some(4));
    assert_eq!(select_version(2, 5, 4, 7), Some(5));
    assert_eq!(select_version(4, 7, 2, 5), Some(5));
    assert_eq!(select_version(1, 10, 3, 6), Some(6));
    assert_eq!(select_version(3, 6, 1, 10), Some(6));
    assert_eq!(select_version(1, 3, 4, 6), None);
    assert_eq!(select_version(4, 6, 1, 3), None);
    assert_eq!(select_version(5, 4, 4, 5), None);
    assert_eq!(select_version(4, 5, 5, 4), None);
}

#[test]
fn version_ranges_must_be_ordered() {
    let mut line = [0; MAXIMUM_LINE];
    for message in [
        Message::Hello {
            minimum_version: 5,
            maximum_version: 4,
        },
        Message::UnsupportedVersion {
            minimum_version: 5,
            maximum_version: 4,
        },
    ] {
        assert_eq!(
            encode_frame(&message, &mut line),
            Err(Error::InvalidMessage)
        );
    }
    assert_eq!(Message::decode(&[0x01, 5, 4]), Err(Error::InvalidMessage));
    assert_eq!(Message::decode(&[0x89, 5, 4]), Err(Error::InvalidMessage));
    assert!(
        !Message::UnsupportedVersion {
            minimum_version: VERSION,
            maximum_version: VERSION,
        }
        .is_request()
    );
}

#[test]
fn digests_reject_unknown_hash_algorithms() {
    for kind in [0x07u8, 0x87u8] {
        for algorithm in [0u8, 2u8, u8::MAX] {
            let mut body = [0u8; 34];
            body[0] = kind;
            body[1] = algorithm;
            assert_eq!(Message::decode(&body), Err(Error::InvalidMessage));
        }
    }
}

#[test]
fn trailing_bytes_and_unknown_kinds_are_rejected() {
    assert_eq!(Message::decode(&[0x0A, 0]), Err(Error::InvalidMessage));
    assert_eq!(
        Message::decode(&[0x01, 4, 4, 0]),
        Err(Error::InvalidMessage)
    );
    assert_eq!(
        Message::decode(&[0x89, 4, 4, 0]),
        Err(Error::InvalidMessage)
    );
    assert_eq!(Message::decode(&[0x7F]), Err(Error::InvalidMessage));
    assert_eq!(Message::decode(&[]), Err(Error::InvalidMessage));
    assert_eq!(
        Message::decode(&[0x81, 1, 2, 0, 2]),
        Err(Error::InvalidMessage)
    );
    let mut write_end = [0u8; 35];
    write_end[0] = 0x07;
    write_end[1] = HashAlgorithm::Sha256 as u8;
    assert_eq!(Message::decode(&write_end), Err(Error::InvalidMessage));
    write_end[0] = 0x87;
    assert_eq!(Message::decode(&write_end), Err(Error::InvalidMessage));
}

#[test]
fn a_write_mode_has_only_permission_bits() {
    let mut line = [0; MAXIMUM_LINE];
    for mode in [0o1000, 0o4755, u16::MAX] {
        let message = Message::WriteBegin {
            path: "/a",
            size: 0,
            mode: Some(mode),
        };
        assert_eq!(
            encode_frame(&message, &mut line),
            Err(Error::InvalidMessage)
        );
    }
    // Kind, path `/a`, size 0 and the mode 0o1000.
    let mut body = [0; 15];
    body[..5].copy_from_slice(&[0x05, 2, 0, b'/', b'a']);
    body[13..].copy_from_slice(&0o1000u16.to_le_bytes());
    assert_eq!(Message::decode(&body), Err(Error::InvalidMessage));
}

#[test]
fn a_changed_byte_fails_the_checksum() {
    let mut line = [0; MAXIMUM_LINE];
    let length = encode_frame(&Message::Read { path: "/file" }, &mut line).unwrap();
    let text = &mut line[3..length - 1];
    text[4] = if text[4] == b'A' { b'B' } else { b'A' };
    assert_eq!(decode_frame(text), Err(Error::InvalidChecksum));
}

#[test]
fn text_lines_echo_and_carriage_returns_are_separated_from_frames() {
    let mut decoder = LineDecoder::new();
    assert_eq!(
        feed(&mut decoder, b"[INFO] booting\r\n"),
        Some(Event::Line {
            text: b"[INFO] booting",
            frame: None
        })
    );

    assert_eq!(
        feed(&mut decoder, b"log ~XC"),
        Some(Event::Line {
            text: b"log ",
            frame: None,
        })
    );

    let mut line = [0; MAXIMUM_LINE];
    let length = encode_frame(&Message::Done, &mut line).unwrap();
    assert_eq!(
        feed(&mut decoder, &line[crate::FRAME_PREFIX.len()..length]),
        Some(Event::Line {
            text: b"",
            frame: Some(Ok(Message::Done)),
        })
    );
    assert_eq!(
        feed(&mut decoder, b"echo ~X~\r\n"),
        Some(Event::Line {
            text: b"echo ~X~",
            frame: None,
        })
    );
    assert_eq!(
        feed(&mut decoder, b"~XC!!!!\n"),
        Some(Event::Line {
            text: b"",
            frame: Some(Err(Error::InvalidEncoding))
        })
    );
}

#[test]
fn long_lines_overflow_and_the_decoder_recovers() {
    let mut decoder = LineDecoder::new();
    for _ in 0..MAXIMUM_LINE + 10 {
        assert!(decoder.push(b'x').is_none());
    }
    assert_eq!(decoder.push(b'\n'), Some(Event::Overflow));
    assert_eq!(decoder.partial_line(), b"");
    assert_eq!(
        feed(&mut decoder, b"ok\n"),
        Some(Event::Line {
            text: b"ok",
            frame: None
        })
    );
    assert_eq!(decoder.push(crate::INTERRUPT), Some(Event::Interrupt));
}

#[test]
fn full_frames_survive_console_prefixes_and_carriage_returns() {
    let mut decoder = LineDecoder::new();
    let data = [42; MAXIMUM_DATA];
    let message = Message::Data { data: &data };
    let mut line = [0; MAXIMUM_LINE];
    let length = encode_frame(&message, &mut line).unwrap();
    assert_eq!(length, MAXIMUM_LINE);

    for text in [
        b"$ ".as_slice(),
        b"$",
        b"log ~XC stray marker ",
        &[b'x'; MAXIMUM_LINE + 1],
    ] {
        for &byte in text {
            decoder.push(byte);
        }
        for &byte in &line[..length - 1] {
            decoder.push(byte);
        }
        assert!(decoder.push(b'\r').is_none());
        assert_eq!(
            decoder.push(b'\n'),
            Some(Event::Line {
                text: b"",
                frame: Some(Ok(message)),
            })
        );
    }
}

#[test]
fn interrupt_discards_text_partial_prefix_and_frame() {
    let mut decoder = LineDecoder::new();
    for partial in [
        b"console ~X".as_slice(),
        b"~XCAAAA",
        &[b'x'; MAXIMUM_LINE + 1],
    ] {
        for &byte in partial {
            decoder.push(byte);
        }
        assert_eq!(decoder.push(crate::INTERRUPT), Some(Event::Interrupt));
        assert_eq!(decoder.partial_line(), b"");
        assert_eq!(
            feed(&mut decoder, b"T shell\n"),
            Some(Event::Line {
                text: b"T shell",
                frame: None,
            })
        );
    }
}

#[test]
fn transfer_frames_from_the_previous_protocol_are_console_text() {
    let line = b"~XT AQE=\n";
    assert_eq!(
        feed(&mut LineDecoder::new(), line),
        Some(Event::Line {
            text: &line[..line.len() - 1],
            frame: None,
        })
    );
}

#[test]
fn welcome_ignores_unknown_service_bits() {
    for (bits, file_transfer, debugging) in [
        (0x80, false, false),
        (0xFD, true, false),
        (0xFE, false, true),
        (0xFF, true, true),
    ] {
        assert_eq!(
            Message::decode(&[0x81, VERSION, 0, 0, 2, bits]),
            Ok(Message::Welcome {
                version: VERSION,
                privileged: false,
                maximum_data: MAXIMUM_DATA as u16,
                services: Services {
                    file_transfer,
                    debugging,
                },
            })
        );
    }
}

#[cfg(not(feature = "debugging"))]
#[test]
fn disabling_debugging_excludes_its_message_kinds() {
    assert_eq!(Message::decode(&[0x40, 4]), Err(Error::InvalidMessage));
}

#[cfg(feature = "debugging")]
#[test]
fn debugging_messages_share_the_frame_limits() {
    use crate::debugging::{
        InputState, MAXIMUM_INPUT_TEXT, MAXIMUM_SELECTOR_FIELD, PixelFormat, Request, Response,
        Screenshot, Selector,
    };

    let selector = [b'a'; MAXIMUM_SELECTOR_FIELD];
    let selector = core::str::from_utf8(&selector).unwrap();
    let text = [b'b'; MAXIMUM_INPUT_TEXT];
    let text = core::str::from_utf8(&text).unwrap();
    let data = [0xA5; MAXIMUM_DATA];

    for request in [
        Request::Diagnostics,
        Request::Capabilities,
        Request::Resolution,
        Request::Screenshot,
        Request::UserInterfaceTree {
            maximum_elements: 64,
            maximum_depth: 16,
        },
        Request::Click(Selector {
            role: selector,
            name: selector,
            text: selector,
            button: selector,
        }),
        Request::PointerClick { x: 319, y: 479 },
        Request::PointerMove { x: 319, y: 479 },
        Request::PointerButton {
            state: InputState::Released,
        },
        Request::Key {
            key: "enter",
            state: InputState::Pressed,
        },
        Request::PressKey { key: "enter" },
        Request::Text { text },
    ] {
        let message = Message::DebugRequest(request);
        assert!(message.is_request());
        round_trip(message);
    }

    for format in [PixelFormat::Rgb565, PixelFormat::Rgba8888] {
        let screenshot = Screenshot {
            width: 3,
            height: 7,
            format,
        };
        let response = Message::DebugResponse(Response::Screenshot(screenshot));
        assert!(!response.is_request());
        round_trip(response);
        assert_eq!(
            screenshot.byte_count(),
            Ok(if format == PixelFormat::Rgb565 {
                42
            } else {
                84
            })
        );
    }
    round_trip(Message::DebugResponse(Response::Data(&data)));
}

#[cfg(feature = "debugging")]
#[test]
fn malformed_debugging_messages_are_rejected() {
    for body in [
        &[0x40, 0x06, 0, 0, 0, 0, 0, 0, 0, 0][..], // An empty selector
        &[0x40, 0x09, 2],                          // An unknown input state
        &[0x40, 0x04, 0],                          // A trailing byte
        &[0xC0, 2],                                // An empty data chunk
        &[0xC0, 1, 0, 0, 0, 4, 0],                 // A zero screenshot width
        &[0xC0, 1, 2, 1, 0, 4, 0],                 // An unknown pixel format
    ] {
        assert_eq!(
            Message::decode(body),
            Err(Error::InvalidMessage),
            "{body:?}"
        );
    }
    assert_eq!(
        Message::decode(&[0xC0, 1, 1, 255, 255, 255, 255]),
        Err(Error::TooLarge)
    );
}
