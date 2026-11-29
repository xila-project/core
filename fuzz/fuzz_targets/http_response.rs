#![no_main]

use libfuzzer_sys::fuzz_target;
use xila_http::{HttpResponseParser, Url, get_body, parse_header, split_lines};

// The line-based response parser that the package and weather applications
// use on server bytes, and the URL parser.
fuzz_target!(|data: &[u8]| {
    let parser = HttpResponseParser::from_buffer(data);
    let _ = parser.get_status_code();
    for (name, value) in parser.get_headers() {
        assert!(!name.starts_with(char::is_whitespace) && !value.ends_with(char::is_whitespace));
    }
    if let Some(body) = parser.get_body() {
        assert!(body.len() <= data.len());
        assert_eq!(get_body(data), Some(body));
    }
    for line in split_lines(data) {
        let _ = parse_header(line);
    }
    if let Ok(text) = core::str::from_utf8(data)
        && let Some(url) = Url::parse(text)
    {
        assert!(url.scheme.len() + url.host.len() + url.path.len() <= text.len() + 1);
        let _ = url.to_string();
    }
});
