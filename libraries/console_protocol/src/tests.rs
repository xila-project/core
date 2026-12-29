use crate::{
    EntryKind, Error, Event, FailureCode, Frame, HashAlgorithm, LineDecoder, MAXIMUM_ARGUMENTS,
    MAXIMUM_DATA, MAXIMUM_LINE, MAXIMUM_PASSWORD, MAXIMUM_PATH, MAXIMUM_TEXT, MAXIMUM_USER_NAME,
    Message, Password, Services, SessionState, VERSION, base64, crc32, decode_frame, encode_frame,
    property, select_version,
};
extern crate std;
use std::{format, string::String, vec::Vec};

/// Letters from `a`. The tests make each password at run time.
fn letters<const N: usize>() -> [u8; N] {
    core::array::from_fn(|index| b'a' + (index % 26) as u8)
}

fn feed<'d>(decoder: &'d mut LineDecoder, bytes: &[u8]) -> Option<Event<'d>> {
    let (last, head) = bytes.split_last().unwrap();
    for &byte in head {
        assert!(decoder.push(byte).is_none(), "an event before the line end");
    }
    decoder.push(*last)
}

/// Number of a request, where a test does not need a specific one.
const NUMBER: u8 = 0xA7;

fn frame(message: Message<'_>) -> Result<Frame<'_>, Error> {
    Ok(Frame {
        number: NUMBER,
        message: Ok(message),
    })
}

fn round_trip(message: Message<'_>) {
    let mut line = [0; MAXIMUM_LINE];
    let length = encode_frame(NUMBER, &message, &mut line).unwrap();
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
            frame: Some(frame(message))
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
    let password = letters::<MAXIMUM_PASSWORD>();
    let password = Password(core::str::from_utf8(&password).unwrap());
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
        Message::Describe,
        Message::Authenticate {
            user_name: &path[..MAXIMUM_USER_NAME],
            password,
        },
        Message::CreateFirstAccount {
            user_name: "",
            password,
        },
        Message::Enable,
        Message::Welcome {
            version: VERSION,
            state: SessionState::Privileged,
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
        Message::Exited {
            status: -1,
            output_size: u32::MAX,
        },
        Message::UnsupportedVersion {
            minimum_version: 2,
            maximum_version: VERSION,
        },
        Message::Property {
            identifier: u8::MAX,
            value: &path[..MAXIMUM_TEXT],
        },
    ] {
        round_trip(message);
    }
}

/// `vectors.txt` has a line for each message without a Cargo feature: a name, the
/// number and the frame. The frames come from a separate encoder.
#[test]
fn messages_match_the_test_vectors() {
    let password = letters::<8>();
    let password = Password(core::str::from_utf8(&password).unwrap());
    let digest = [7; 32];
    let algorithm = HashAlgorithm::Sha256;
    let messages = [
        (
            "hello",
            Message::Hello {
                minimum_version: 5,
                maximum_version: 5,
            },
        ),
        ("statistics", Message::Statistics { path: "/" }),
        ("list", Message::List { path: "/users" }),
        ("read", Message::Read { path: "/a" }),
        (
            "write_begin",
            Message::WriteBegin {
                path: "/a",
                size: 3,
                mode: Some(0o755),
            },
        ),
        (
            "write_begin_without_mode",
            Message::WriteBegin {
                path: "/a",
                size: 3,
                mode: None,
            },
        ),
        ("write_data", Message::WriteData { data: b"abc" }),
        ("write_end", Message::WriteEnd { algorithm, digest }),
        ("remove", Message::Remove { path: "/a" }),
        (
            "run",
            Message::Run {
                path: "package",
                arguments: "list\0-v",
            },
        ),
        ("end", Message::End),
        ("describe", Message::Describe),
        (
            "authenticate",
            Message::Authenticate {
                user_name: "alice",
                password,
            },
        ),
        (
            "create_first_account",
            Message::CreateFirstAccount {
                user_name: "alice",
                password,
            },
        ),
        ("enable", Message::Enable),
        (
            "welcome",
            Message::Welcome {
                version: 5,
                state: SessionState::SignInRequired,
                maximum_data: 512,
                services: Services::default(),
            },
        ),
        ("done", Message::Done),
        (
            "failure",
            Message::Failure {
                code: FailureCode::AuthenticationFailed,
                text: "wait",
            },
        ),
        (
            "file_statistics",
            Message::FileStatistics {
                kind: EntryKind::File,
                size: 12,
            },
        ),
        (
            "entry",
            Message::Entry {
                kind: EntryKind::Directory,
                size: 0,
                name: "users",
            },
        ),
        ("data", Message::Data { data: b"abc" }),
        ("data_end", Message::DataEnd { algorithm, digest }),
        (
            "exited",
            Message::Exited {
                status: -1,
                output_size: 700,
            },
        ),
        (
            "unsupported_version",
            Message::UnsupportedVersion {
                minimum_version: 5,
                maximum_version: 5,
            },
        ),
        (
            "property",
            Message::Property {
                identifier: property::BOARD,
                value: "wt32-sc01-plus",
            },
        ),
        (
            "failure_no_space",
            Message::Failure {
                code: FailureCode::NoSpace,
                text: "full",
            },
        ),
    ];
    let vectors: Vec<_> = include_str!("../vectors.txt").lines().collect();
    assert_eq!(vectors.len(), messages.len());
    let mut line = [0; MAXIMUM_LINE];
    for ((number, (name, message)), vector) in (1..).zip(messages).zip(vectors) {
        let length = encode_frame(number, &message, &mut line).unwrap();
        let frame = core::str::from_utf8(&line[..length - 1]).unwrap();
        assert_eq!(format!("{name} {number} {frame}"), vector);
        assert_eq!(
            decode_frame(&mut line[crate::FRAME_PREFIX.len()..length - 1]),
            Ok(Frame {
                number,
                message: Ok(message)
            })
        );
    }
}

#[test]
fn requests_have_a_kind_below_the_responses() {
    let mut line = [0; MAXIMUM_LINE];
    for vector in include_str!("../vectors.txt").lines() {
        let (_, frame) = vector.split_once(" ~XC").unwrap();
        line[..frame.len()].copy_from_slice(frame.as_bytes());
        let frame = decode_frame(&mut line[..frame.len()]).unwrap();
        let message = frame.message.unwrap();
        let mut body = [0; crate::MAXIMUM_PAYLOAD];
        message.encode(&mut body).unwrap();
        assert_eq!(message.is_request(), body[0] < 0x80, "{vector}");
    }
}

#[test]
fn credentials_over_their_limit_are_rejected() {
    let mut line = [0; MAXIMUM_LINE];
    let long = letters::<{ MAXIMUM_PASSWORD + 1 }>();
    let long = core::str::from_utf8(&long).unwrap();
    for (user_name, password) in [(&long[..MAXIMUM_USER_NAME + 1], ""), ("alice", long)] {
        let password = Password(password);
        for message in [
            Message::Authenticate {
                user_name,
                password,
            },
            Message::CreateFirstAccount {
                user_name,
                password,
            },
        ] {
            line.fill(b'x');
            assert_eq!(
                encode_frame(NUMBER, &message, &mut line),
                Err(Error::TooLarge)
            );
            assert_eq!(line, [0; MAXIMUM_LINE], "the user name stays");
        }
    }
    for kind in [0x0C, 0x0D] {
        let mut body = [b'a'; 3 + MAXIMUM_USER_NAME + 1];
        body[0] = kind;
        body[1..3].copy_from_slice(&(MAXIMUM_USER_NAME as u16 + 1).to_le_bytes());
        assert_eq!(Message::decode(&body), Err(Error::TooLarge));
        let mut body = [b'a'; 5 + MAXIMUM_PASSWORD + 1];
        body[0] = kind;
        body[1..3].fill(0);
        body[3..5].copy_from_slice(&(MAXIMUM_PASSWORD as u16 + 1).to_le_bytes());
        assert_eq!(Message::decode(&body), Err(Error::TooLarge));
        // The password is not UTF-8, and it is missing.
        assert_eq!(
            Message::decode(&[kind, 0, 0, 1, 0, 0xFF]),
            Err(Error::InvalidMessage)
        );
        assert_eq!(Message::decode(&[kind, 0, 0]), Err(Error::InvalidMessage));
    }
}

#[test]
fn debug_text_does_not_show_a_password() {
    let password = letters::<8>();
    let password = core::str::from_utf8(&password).unwrap();
    for message in [
        Message::Authenticate {
            user_name: "root",
            password: Password(password),
        },
        Message::CreateFirstAccount {
            user_name: "root",
            password: Password(password),
        },
    ] {
        let text = format!("{message:?}");
        assert!(text.contains("root"));
        assert!(!text.contains(password), "{text}");
    }
}

#[test]
fn a_password_does_not_stay_in_the_decoder() {
    let password = letters::<64>();
    let message = Message::Authenticate {
        user_name: "alice",
        password: Password(core::str::from_utf8(&password).unwrap()),
    };
    let mut line = [0; MAXIMUM_LINE];
    let length = encode_frame(NUMBER, &message, &mut line).unwrap();
    let too_long = [b'x'; MAXIMUM_LINE + 1];
    // The bytes of the frame, then what comes after them.
    for (end, rest) in [
        // The caller erases a complete frame and the start of a frame.
        (length, &b""[..]),
        (length - 8, b""),
        // The decoder erases each line that it loses.
        (length - 8, &[crate::INTERRUPT]),
        (length - 8, crate::FRAME_PREFIX),
        (length - 8, &[&too_long[..], b"\n"].concat()),
    ] {
        let mut decoder = LineDecoder::new();
        for &byte in &line[..end] {
            decoder.push(byte);
        }
        assert_ne!(decoder.line, [0; MAXIMUM_LINE]);
        for &byte in rest {
            decoder.push(byte);
        }
        if rest.is_empty() {
            decoder.erase();
        }
        assert_eq!(decoder.line, [0; MAXIMUM_LINE]);
        decoder.push(b'\n');
        assert_eq!(decoder.partial_line(), b"");
        assert_eq!(
            feed(&mut decoder, b"ok\n"),
            Some(Event::Line {
                text: b"ok",
                frame: None
            })
        );
    }
    crate::erase(&mut line);
    assert_eq!(line, [0; MAXIMUM_LINE]);
}

#[test]
fn a_dropped_decoder_erases_its_buffer() {
    let mut decoder = core::mem::ManuallyDrop::new(LineDecoder::new());
    for &byte in b"~XCAAAA" {
        decoder.push(byte);
    }
    assert_ne!(decoder.line, [0; MAXIMUM_LINE]);
    // SAFETY: Nothing drops the decoder again, and its fields have no drop code:
    // the array stays valid.
    unsafe { core::ptr::drop_in_place(&mut *decoder) };
    assert_eq!(decoder.line, [0; MAXIMUM_LINE]);
}

/// The values never change: a board keeps the ones of its firmware.
#[test]
fn the_wire_values_do_not_change() {
    let mut body = [0; crate::MAXIMUM_PAYLOAD];
    for (state, value) in [
        (SessionState::AccountRequired, 0),
        (SessionState::SignInRequired, 1),
        (SessionState::Disabled, 2),
        (SessionState::Unprivileged, 3),
        (SessionState::Privileged, 4),
    ] {
        let message = Message::Welcome {
            version: VERSION,
            state,
            maximum_data: 512,
            services: Services::default(),
        };
        let length = message.encode(&mut body).unwrap();
        assert_eq!(body[..length], [0x81, 5, value, 0, 2, 0]);
        assert_eq!(Message::decode(&body[..length]), Ok(message));
    }
    for (code, value) in [
        (FailureCode::InvalidRequest, 0),
        (FailureCode::NotFound, 1),
        (FailureCode::PermissionDenied, 2),
        (FailureCode::DigestMismatch, 3),
        (FailureCode::SizeMismatch, 4),
        (FailureCode::Failed, 5),
        (FailureCode::AuthenticationFailed, 6),
        (FailureCode::NoSpace, 7),
    ] {
        let message = Message::Failure { code, text: "" };
        let length = message.encode(&mut body).unwrap();
        assert_eq!(body[..length], [0x83, value, 0, 0]);
        assert_eq!(Message::decode(&body[..length]), Ok(message));
    }
    assert_eq!(
        [
            property::BOARD,
            property::VERSION,
            property::COMMIT,
            property::BUILD_DATE,
            property::TARGET,
            property::FLASH_LAYOUT,
            property::LOCALE,
            property::STORAGE_SIZE,
            property::STORAGE_FREE,
            property::STORAGE_FORMAT,
            property::USER_NAME,
        ],
        [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
    );
}

#[test]
fn a_new_account_needs_a_password_that_a_login_prompt_can_read() {
    let letters = letters::<{ MAXIMUM_PASSWORD + 1 }>();
    let letters = core::str::from_utf8(&letters).unwrap();
    for (password, valid) in [
        (letters[..0].into(), false),
        (letters[..1].into(), true),
        (letters[..MAXIMUM_PASSWORD].into(), true),
        (letters.into(), false),
        (format!("{}é ~X", &letters[..5]), true),
        (format!("{}~XC", &letters[..5]), true),
        (format!("~XC{}", &letters[..5]), false),
        (format!("{}\n", &letters[..5]), false),
        (format!("{}\u{85}", &letters[..5]), false),
    ] {
        let password: String = password;
        assert_eq!(
            Password(&password).is_valid_for_new_account(),
            valid,
            "a password of {} bytes",
            password.len()
        );
    }
}

#[test]
fn a_later_failure_code_is_a_general_failure() {
    assert_eq!(
        Message::decode(&[0x83, 0xFF, 0, 0]),
        Ok(Message::Failure {
            code: FailureCode::Failed,
            text: "",
        })
    );
    assert_eq!(
        Message::decode(&[0x81, VERSION, 5, 0, 2, 0]),
        Err(Error::InvalidMessage),
        "an unknown session state"
    );
}

#[test]
fn only_a_correct_checksum_gives_the_number_of_an_unknown_request() {
    // An unknown kind, `End` with a byte too many, and a path over its limit.
    for (content, error) in [
        (&[NUMBER, 0x3F][..], Error::InvalidMessage),
        (&[NUMBER, 0x0A, 0], Error::InvalidMessage),
        (&[NUMBER, 0x02, 0xFF, 0xFF], Error::TooLarge),
    ] {
        let mut text = [0; 16];
        text[..content.len()].copy_from_slice(content);
        let length = content.len() + 4;
        text[content.len()..length].copy_from_slice(&crc32(content).to_le_bytes());
        let length = base64::encode(&mut text, length).unwrap();
        assert_eq!(
            decode_frame(&mut text[..length]),
            Ok(Frame {
                number: NUMBER,
                message: Err(error)
            })
        );
    }
    // Text that a person can type, and a number without a message.
    let mut number = [NUMBER, 0, 0, 0, 0, 0, 0, 0];
    number[1..5].copy_from_slice(&crc32(&[NUMBER]).to_le_bytes());
    base64::encode(&mut number, 5).unwrap();
    for text in [&b""[..], b"AAAA", b"AAAAAAAA", &number] {
        assert_eq!(
            decode_frame(&mut text.to_vec()),
            Err(Error::InvalidChecksum),
            "{text:?}"
        );
    }
    // Two lines without the line feed between them.
    assert_eq!(
        decode_frame(&mut [b'A'; MAXIMUM_LINE - 3]),
        Err(Error::InvalidEncoding)
    );
}

#[test]
fn a_welcome_of_version_4_is_not_a_state_of_this_version() {
    for privileged in [0, 1] {
        let content = [0x81, 4, privileged, 0, 2, 1];
        let mut text = [0; 16];
        text[..6].copy_from_slice(&content);
        text[6..10].copy_from_slice(&crc32(&content).to_le_bytes());
        let length = base64::encode(&mut text, 10).unwrap();
        let frame = decode_frame(&mut text[..length]).unwrap();
        assert_eq!(frame.message, Err(Error::InvalidMessage));
    }
}

#[test]
fn the_largest_frame_fits_the_line_limit() {
    let path = core::str::from_utf8(&[b'a'; MAXIMUM_PATH]).unwrap();
    let arguments = core::str::from_utf8(&[b'b'; MAXIMUM_ARGUMENTS]).unwrap();
    let mut line = [0; MAXIMUM_LINE];
    let run = Message::Run { path, arguments };
    let write = Message::WriteData {
        data: &[0; MAXIMUM_DATA],
    };
    for message in [run, write] {
        assert_eq!(encode_frame(NUMBER, &message, &mut line), Ok(MAXIMUM_LINE));
    }
}

#[test]
fn fields_over_their_limit_are_rejected() {
    let mut line = [0; MAXIMUM_LINE];
    let data = [0; MAXIMUM_DATA + 1];
    assert_eq!(
        encode_frame(NUMBER, &Message::WriteData { data: &data }, &mut line),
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
            encode_frame(NUMBER, &message, &mut line),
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
            encode_frame(NUMBER, &message, &mut line),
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
    let length = encode_frame(NUMBER, &Message::Read { path: "/file" }, &mut line).unwrap();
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
    let length = encode_frame(NUMBER, &Message::Done, &mut line).unwrap();
    assert_eq!(
        feed(&mut decoder, &line[crate::FRAME_PREFIX.len()..length]),
        Some(Event::Line {
            text: b"",
            frame: Some(frame(Message::Done)),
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
    let message = Message::WriteData { data: &data };
    let mut line = [0; MAXIMUM_LINE];
    let length = encode_frame(NUMBER, &message, &mut line).unwrap();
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
                frame: Some(frame(message)),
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
            Message::decode(&[0x81, VERSION, 3, 0, 2, bits]),
            Ok(Message::Welcome {
                version: VERSION,
                state: SessionState::Unprivileged,
                maximum_data: 512,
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
