#![no_main]

use libfuzzer_sys::fuzz_target;
use xila_http::framing::{BodyDecoder, parse_response_head};

/// Headers that Platforms' HTTP exchange device accepts per response.
const MAX_HEADERS: usize = 32;

// Response framing: `parse_response_head` on server bytes, then the body
// decoder fed once with the whole body and again in pieces. The first byte
// selects a HEAD request and the piece size; the rest is the server stream.
fuzz_target!(|data: &[u8]| {
    let Some((&control, stream)) = data.split_first() else {
        return;
    };
    let head_request = control & 1 != 0;
    let Ok(Some(head)) = parse_response_head::<MAX_HEADERS>(stream, head_request) else {
        return;
    };
    assert!(head.length <= stream.len(), "head longer than the input");
    // The head alone parses to the same result.
    match parse_response_head::<MAX_HEADERS>(&stream[..head.length], head_request) {
        Ok(Some(again)) => {
            assert_eq!(again.length, head.length);
            assert_eq!(again.status, head.status);
            assert_eq!(again.body, head.body);
        }
        other => panic!("head prefix parsed differently: {other:?}"),
    }

    let body = &stream[head.length..];
    let mut whole = body.to_vec();
    let mut whole_decoder = BodyDecoder::new(head.body);
    let whole_result = whole_decoder.decode(&mut whole);

    let piece_size = usize::from(control >> 1) + 1;
    let mut piece_decoder = BodyDecoder::new(head.body);
    let mut pieces_output = Vec::new();
    let mut pieces_result = Ok(());
    for piece in body.chunks(piece_size) {
        let mut buffer = piece.to_vec();
        match piece_decoder.decode(&mut buffer) {
            Ok(length) => {
                assert!(length <= buffer.len(), "decoded more bytes than the input");
                pieces_output.extend_from_slice(&buffer[..length]);
            }
            Err(error) => {
                pieces_result = Err(error);
                break;
            }
        }
    }

    match whole_result {
        Ok(length) => {
            assert!(length <= whole.len(), "decoded more bytes than the input");
            assert_eq!(
                pieces_result,
                Ok(()),
                "pieces failed where the whole body did not"
            );
            assert_eq!(
                &whole[..length],
                &pieces_output[..],
                "pieces decoded differently"
            );
            assert_eq!(whole_decoder.is_complete(), piece_decoder.is_complete());
            assert_eq!(whole_decoder.finish(), piece_decoder.finish());
        }
        Err(_) => assert!(
            pieces_result.is_err(),
            "pieces accepted a body the whole decode rejected"
        ),
    }
});
