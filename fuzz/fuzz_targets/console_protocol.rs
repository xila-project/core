#![no_main]

use console_protocol::{Event, LineDecoder, MAXIMUM_LINE, Message, encode_frame};
use libfuzzer_sys::fuzz_target;

// Console bytes from a transfer host or a board. The responder and the
// `xila device` command push every received byte into a `LineDecoder`. A
// decoded frame encodes to a line that decodes to the same message. A decoded
// message body encodes to a body that decodes to the same message, and that
// body encodes to itself. The first encoding can differ from the input,
// because decoding drops unknown service bits (record 0370).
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
        let mut body = [0; console_protocol::MAXIMUM_PAYLOAD];
        let length = message.encode(&mut body).expect("a decoded body encodes");
        let decoded = Message::decode(&body[..length]).expect("an encoded body decodes");
        assert!(decoded == message, "body round trip changed the message");
        let mut again = [0; console_protocol::MAXIMUM_PAYLOAD];
        let again_length = decoded.encode(&mut again).expect("a decoded body encodes");
        assert_eq!(
            &again[..again_length],
            &body[..length],
            "body encoding is not stable"
        );
    }
});
