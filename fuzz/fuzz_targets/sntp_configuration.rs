#![no_main]

use libfuzzer_sys::fuzz_target;
use network::fuzzing::{MAXIMUM_SNTP_CONFIGURATION_SIZE, parse_sntp_configuration};

// The SNTP configuration reader: `/configuration/system/sntp.json` is read up
// to `MAXIMUM_SNTP_CONFIGURATION_SIZE` bytes and parsed with miniserde.
fuzz_target!(|data: &[u8]| {
    if data.len() > MAXIMUM_SNTP_CONFIGURATION_SIZE {
        return;
    }
    let Ok(text) = core::str::from_utf8(data) else {
        return;
    };
    if let Some((servers, interval)) = parse_sntp_configuration(text) {
        assert!((1..=3).contains(&servers), "{servers} servers accepted");
        assert!(interval.as_secs() >= 60 && interval.as_secs() <= 7 * 24 * 3600);
    }
});
