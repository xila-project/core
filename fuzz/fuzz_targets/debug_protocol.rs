#![no_main]

use debug_protocol::{
    MAX_REQUEST_BYTES, Request, ScreenshotMetadata, validate_request, validate_screenshot_metadata,
};
use libfuzzer_sys::fuzz_target;

// Debug protocol frames from a debug client. Platforms decodes a request with
// `serde_json::from_slice` under `MAX_REQUEST_BYTES`, then calls
// `validate_request`; the client decodes screenshot metadata the same way and
// checks it with `validate_screenshot_metadata`. A valid request encodes and
// decodes to itself.
fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_REQUEST_BYTES {
        return;
    }
    if let Ok(request) = serde_json::from_slice::<Request>(data)
        && validate_request(&request).is_ok()
    {
        let encoded = serde_json::to_vec(&request).expect("a decoded request encodes");
        let decoded: Request =
            serde_json::from_slice(&encoded).expect("an encoded request decodes");
        assert_eq!(decoded, request, "request round trip changed the request");
    }
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(data)
        && let Ok(metadata) = serde_json::from_value::<ScreenshotMetadata>(value)
    {
        let _ = validate_screenshot_metadata(metadata);
    }
});
