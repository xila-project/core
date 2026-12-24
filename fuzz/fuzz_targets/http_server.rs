#![no_main]

use libfuzzer_sys::fuzz_target;
use xila_http::{
    framing::parse_response_head,
    server::{EMPTY_HEADER, Header, parse_request_head},
};

// The first byte selects a split point. The remaining bytes are the request.
fuzz_target!(|data: &[u8]| {
    let Some((&control, input)) = data.split_first() else {
        return;
    };
    let mut headers = [EMPTY_HEADER; 16];
    let Ok(Some(head)) = parse_request_head(input, 2048, &mut headers) else {
        return;
    };
    assert!(head.length <= input.len().min(2048));
    let split = usize::from(control) % head.length;
    let mut slots = [EMPTY_HEADER; 16];
    assert!(
        parse_request_head(&input[..split], 2048, &mut slots)
            .unwrap()
            .is_none()
    );
    let again = parse_request_head(&input[..head.length], head.length, &mut slots)
        .unwrap()
        .unwrap();
    assert_eq!(again.headers, head.headers);
    assert_eq!(again.body, head.body);
    assert_eq!(again.keep_alive, head.keep_alive);

    // Check an application that reflects untrusted bytes in a field.
    let value = &input[head.length..];
    let fields = [Header {
        name: "X-Test",
        value,
    }];
    let mut output = [0; 512];
    if let Ok(response) = head
        .response_writer()
        .write(&mut output, 200, &fields, value)
    {
        assert!(!value.iter().any(|&byte| matches!(byte, b'\r' | b'\n')));
        let parsed = parse_response_head::<3>(response.head, head.method == "HEAD")
            .unwrap()
            .unwrap();
        assert_eq!(parsed.length, response.head.len());
        assert_eq!(
            response.body,
            if head.method == "HEAD" { &[] } else { value }
        );
    }
});
