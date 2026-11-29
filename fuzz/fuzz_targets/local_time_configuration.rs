#![no_main]

use libfuzzer_sys::fuzz_target;
use local_time::{MAXIMUM_CONFIGURATION_SIZE, Setting};

// The time zone configuration reader: `/configuration/system/time_zone.json`
// is read up to `MAXIMUM_CONFIGURATION_SIZE` bytes and parsed with miniserde.
// A parsed setting writes and parses back to itself.
fuzz_target!(|data: &[u8]| {
    if data.len() > MAXIMUM_CONFIGURATION_SIZE {
        return;
    }
    let Ok(text) = core::str::from_utf8(data) else {
        return;
    };
    let Some(setting) = Setting::from_json(text) else {
        return;
    };
    let _ = setting.time_zone();
    let written = setting.to_json();
    assert_eq!(
        Setting::from_json(&written).as_ref(),
        Some(&setting),
        "configuration round trip changed the setting"
    );
});
