#![no_main]

use console_protocol::{
    Event, LineDecoder, MAXIMUM_LINE, MAXIMUM_PASSWORD, MAXIMUM_USER_NAME, Message, decode_frame,
    encode_frame,
};
use libfuzzer_sys::fuzz_target;

// Console bytes from a transfer host or a board. The responder and the
// `xila device` command push every received byte into a `LineDecoder`. A
// decoded frame encodes to a line that decodes to the same message. A decoded
// message body encodes to a body that decodes to the same message, and that
// body encodes to itself. The first encoding can differ from the input,
// because decoding drops unknown service bits (record 0370) and unknown failure
// codes (record 0469).
//
// A person or a program without an account can send these bytes: a board decodes
// frames before the sign-in, and the login prompt decodes one line as a frame.
// The credentials of a decoded message must stay in their limits.
fuzz_target!(|data: &[u8]| {
    let mut login_line = data.to_vec();
    if let Ok(frame) = decode_frame(&mut login_line)
        && let Ok(message) = frame.message
    {
        check_credentials(&message);
    }
    let mut decoder = LineDecoder::new();
    for &byte in data {
        if let Some(Event::Line {
            frame: Some(Ok(frame)),
            ..
        }) = decoder.push(byte)
            && let Ok(message) = frame.message
        {
            check_credentials(&message);
            let mut line = [0; MAXIMUM_LINE];
            let length =
                encode_frame(frame.number, &message, &mut line).expect("a decoded message encodes");
            let mut check = LineDecoder::new();
            let mut decoded = None;
            for &byte in &line[..length] {
                if let Some(Event::Line {
                    frame: Some(result),
                    ..
                }) = check.push(byte)
                {
                    decoded = Some(result.expect("an encoded frame decodes") == frame);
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

fn check_credentials(message: &Message<'_>) {
    if let Message::Authenticate {
        user_name,
        password,
    }
    | Message::CreateFirstAccount {
        user_name,
        password,
    } = message
    {
        assert!(user_name.len() <= MAXIMUM_USER_NAME && password.0.len() <= MAXIMUM_PASSWORD);
    }
}
