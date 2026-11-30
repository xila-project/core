#![no_main]

use libfuzzer_sys::fuzz_target;
use time_zone::{DateTime, LocalToUtc, TimeZone};

// The POSIX TZ string parser and the conversions on the parsed zone. The TZ
// string comes from the time zone configuration file or the `TZ` environment
// variable of a process. The first 8 bytes give a UTC instant.
fuzz_target!(|data: &[u8]| {
    let (instant, text) = match data.split_first_chunk::<8>() {
        Some((instant, text)) => (i64::from_le_bytes(*instant), text),
        None => (0, data),
    };
    let Ok(text) = core::str::from_utf8(text) else {
        return;
    };
    let Ok(zone) = TimeZone::parse(text) else {
        return;
    };
    let _ = zone.standard_abbreviation();
    let _ = zone.daylight_saving_abbreviation();
    let _ = (zone.start_rule(), zone.end_rule());
    // Keep the instant inside the range that the conversions support.
    let instant = instant % (1 << 40);
    let offset = zone.offset_at(instant);
    assert!(
        offset.unsigned_abs() <= 2 * 24 * 3600,
        "offset {offset} out of range"
    );
    let local = zone.from_utc(instant);
    assert!(
        local.date_time.is_valid(),
        "invalid local time {:?}",
        local.date_time
    );
    match zone.to_utc(local.date_time) {
        LocalToUtc::Unique(utc) => assert_eq!(utc, instant, "round trip changed the instant"),
        LocalToUtc::Ambiguous { earlier, later } => {
            assert!(earlier < later);
            assert!(
                earlier == instant || later == instant,
                "round trip lost the instant"
            );
        }
        LocalToUtc::Nonexistent => panic!("a local time from from_utc does not exist"),
    }
    // Arbitrary local fields must not panic.
    let bytes = instant.to_le_bytes();
    let _ = zone.to_utc(DateTime {
        year: i64::from(i16::from_le_bytes([bytes[0], bytes[1]])),
        month: bytes[2],
        day: bytes[3],
        hour: bytes[4],
        minute: bytes[5],
        second: bytes[6],
    });
});
