#![no_main]

use libfuzzer_sys::fuzz_target;
use transfer_protocol::{Event, LineDecoder, MAXIMUM_LINE, Message, encode_frame};

// Console bytes from a transfer host or a board. The responder and the
// `xila device` command push every received byte into a `LineDecoder`. A
// decoded frame encodes to a line that decodes to the same message, and a
// decoded message body encodes to the same bytes.
fuzz_target!(|data: &[u8]| {
    let mut decoder = LineDecoder::new();
    for &byte in data {
        if let Some(Event::Line {
            frame: Some(Ok(message)),
            ..
        }) = decoder.push(byte)
        {
            let mut line = [0; MAXIMUM_LINE];
            let length = encode_frame(&message, &mut line).expect("a decoded message encodes");
            let mut check = LineDecoder::new();
            let mut decoded = None;
            for &byte in &line[..length] {
                if let Some(Event::Line {
                    frame: Some(result),
                    ..
                }) = check.push(byte)
                {
                    decoded = Some(result.expect("an encoded frame decodes") == message);
                }
            }
            assert_eq!(decoded, Some(true), "frame round trip changed the message");
        }
    }
    if let Ok(message) = Message::decode(data) {
        let mut body = [0; transfer_protocol::MAXIMUM_PAYLOAD];
        let length = message.encode(&mut body).expect("a decoded body encodes");
        assert_eq!(&body[..length], data, "body round trip changed the bytes");
    }
});
