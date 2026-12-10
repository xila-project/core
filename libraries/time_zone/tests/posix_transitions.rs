//! Conversion tests whose expected values follow from the POSIX TZ rules
//! themselves, worked out by hand from the rule text (which Sunday of which
//! month, at which local time, with which offset), not from the code under
//! test. The zones cover a spring gap and an autumn overlap in both conversion
//! directions, winter and summer offsets, non-hour offsets (UTC+5:45 and the
//! quarter-hour offsets of the Chatham Islands), a 30-minute daylight saving
//! shift (Lord Howe), southern-hemisphere rules (Lord Howe, Chatham,
//! Santiago) and date and year rollover across an offset change (Santiago
//! changes at 24:00, the date line zones cross New Year, and the daylight
//! saving period of the southern zones crosses New Year).
//!
//! The TZ strings are the POSIX footers of tzdata 2026f for the named zones.

use time_zone::{DateTime, LocalToUtc, TimeZone};

const fn date_time(year: i64, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> DateTime {
    DateTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
    }
}

#[test]
fn asia_kathmandu_utc_plus_5_45_without_daylight_saving() {
    // `<+0545>-5:45` is 5 hours 45 minutes east of UTC: 20_700 seconds.
    let kathmandu = TimeZone::parse("<+0545>-5:45").unwrap();
    assert_eq!(kathmandu.standard_abbreviation(), "+0545");
    assert_eq!(kathmandu.standard_offset_seconds(), 20_700);
    assert!(!kathmandu.has_daylight_saving());

    // The epoch is 1970-01-01 05:45:00 local.
    let local = kathmandu.from_utc(0);
    assert_eq!(local.date_time, date_time(1970, 1, 1, 5, 45, 0));
    assert_eq!(local.offset_seconds, 20_700);
    assert_eq!(local.abbreviation, "+0545");
    assert!(!local.daylight_saving);

    // 2024-06-01 00:00:00 UTC is 05:45:00 local the same day.
    let local = kathmandu.from_utc(1_717_200_000);
    assert_eq!(local.date_time, date_time(2024, 6, 1, 5, 45, 0));
    assert_eq!(local.offset_seconds, 20_700);
    assert_eq!(
        kathmandu.to_utc(date_time(2024, 6, 1, 5, 45, 0)),
        LocalToUtc::Unique(1_717_200_000)
    );

    // Year rollover: local 2025-01-01 00:00:00 is 2024-12-31 18:15:00 UTC,
    // because 00:00 minus 5:45 is 18:15 of the previous day.
    assert_eq!(
        kathmandu.to_utc(date_time(2025, 1, 1, 0, 0, 0)),
        LocalToUtc::Unique(1_735_668_900)
    );
    let local = kathmandu.from_utc(1_735_668_900);
    assert_eq!(local.date_time, date_time(2025, 1, 1, 0, 0, 0));
    assert_eq!(local.offset_seconds, 20_700);
}

#[test]
fn date_line_zones_roll_the_year_over() {
    // `<+14>-14`, Kiritimati: 2024-12-31 10:00:00 UTC is 2025-01-01 00:00:00
    // local, so the year rolls forward.
    let kiritimati = TimeZone::parse("<+14>-14").unwrap();
    assert_eq!(kiritimati.standard_offset_seconds(), 50_400);
    let local = kiritimati.from_utc(1_735_639_200); // 2024-12-31 10:00:00 UTC
    assert_eq!(local.date_time, date_time(2025, 1, 1, 0, 0, 0));
    assert_eq!(local.offset_seconds, 50_400);
    assert_eq!(local.abbreviation, "+14");
    assert_eq!(
        kiritimati.to_utc(date_time(2025, 1, 1, 0, 0, 0)),
        LocalToUtc::Unique(1_735_639_200)
    );

    // `SST11`, Pago Pago: 2025-01-01 00:30:00 UTC is 2024-12-31 13:30:00
    // local, so the year rolls backward.
    let pago_pago = TimeZone::parse("SST11").unwrap();
    assert_eq!(pago_pago.standard_offset_seconds(), -39_600);
    let local = pago_pago.from_utc(1_735_691_400); // 2025-01-01 00:30:00 UTC
    assert_eq!(local.date_time, date_time(2024, 12, 31, 13, 30, 0));
    assert_eq!(local.offset_seconds, -39_600);
    assert_eq!(local.abbreviation, "SST");
    assert_eq!(
        pago_pago.to_utc(date_time(2024, 12, 31, 13, 30, 0)),
        LocalToUtc::Unique(1_735_691_400)
    );
}

#[test]
fn australia_lord_howe_thirty_minute_daylight_saving_shift() {
    // `<+1030>-10:30<+11>-11,M10.1.0,M4.1.0`: standard time is UTC+10:30
    // (37_800 seconds), daylight saving time is UTC+11:00 (39_600 seconds),
    // so the shift is only 30 minutes. The rules are southern hemisphere:
    // daylight saving starts on the first Sunday of October at 02:00 local
    // standard time and ends on the first Sunday of April at 02:00 local
    // daylight saving time.
    let lord_howe = TimeZone::parse("<+1030>-10:30<+11>-11,M10.1.0,M4.1.0").unwrap();
    assert_eq!(lord_howe.standard_abbreviation(), "+1030");
    assert_eq!(lord_howe.standard_offset_seconds(), 37_800);
    assert_eq!(lord_howe.daylight_saving_abbreviation(), Some("+11"));
    assert_eq!(lord_howe.daylight_saving_offset_seconds(), Some(39_600));

    // Winter (July): 2024-07-15 12:00:00 UTC is 22:30:00 at +10:30.
    let local = lord_howe.from_utc(1_721_044_800);
    assert_eq!(local.date_time, date_time(2024, 7, 15, 22, 30, 0));
    assert_eq!(local.offset_seconds, 37_800);
    assert_eq!(local.abbreviation, "+1030");
    assert!(!local.daylight_saving);

    // Summer (January): 2024-01-15 12:00:00 UTC is 23:00:00 at +11:00.
    let local = lord_howe.from_utc(1_705_320_000);
    assert_eq!(local.date_time, date_time(2024, 1, 15, 23, 0, 0));
    assert_eq!(local.offset_seconds, 39_600);
    assert_eq!(local.abbreviation, "+11");
    assert!(local.daylight_saving);

    // Spring gap (southern October): the first Sunday of October 2024 is
    // October 6, so daylight saving starts at 2024-10-06 02:00:00 local
    // standard time, that is 2024-10-05 15:30:00 UTC. The clock jumps from
    // 02:00:00 to 02:30:00, so local 02:00:00 to 02:29:59 does not exist.
    let start_utc = 1_728_142_200; // 2024-10-05 15:30:00 UTC
    let local = lord_howe.from_utc(start_utc - 1);
    assert_eq!(local.date_time, date_time(2024, 10, 6, 1, 59, 59));
    assert_eq!(local.offset_seconds, 37_800);
    assert_eq!(local.abbreviation, "+1030");
    let local = lord_howe.from_utc(start_utc);
    assert_eq!(local.date_time, date_time(2024, 10, 6, 2, 30, 0));
    assert_eq!(local.offset_seconds, 39_600);
    assert_eq!(local.abbreviation, "+11");
    assert!(local.daylight_saving);
    assert_eq!(
        lord_howe.to_utc(date_time(2024, 10, 6, 2, 0, 0)),
        LocalToUtc::Nonexistent
    );
    assert_eq!(
        lord_howe.to_utc(date_time(2024, 10, 6, 2, 15, 0)),
        LocalToUtc::Nonexistent
    );
    assert_eq!(
        lord_howe.to_utc(date_time(2024, 10, 6, 2, 30, 0)),
        LocalToUtc::Unique(start_utc)
    );

    // Autumn overlap (southern April): the first Sunday of April 2024 is
    // April 7, so daylight saving ends at 2024-04-07 02:00:00 local daylight
    // saving time, that is 2024-04-06 15:00:00 UTC. The clock goes back from
    // 02:00:00 to 01:30:00, so local 01:30:00 to 01:59:59 happens twice.
    let end_utc = 1_712_415_600; // 2024-04-06 15:00:00 UTC
    let local = lord_howe.from_utc(end_utc - 1);
    assert_eq!(local.date_time, date_time(2024, 4, 7, 1, 59, 59));
    assert_eq!(local.offset_seconds, 39_600);
    assert_eq!(local.abbreviation, "+11");
    assert!(local.daylight_saving);
    let local = lord_howe.from_utc(end_utc);
    assert_eq!(local.date_time, date_time(2024, 4, 7, 1, 30, 0));
    assert_eq!(local.offset_seconds, 37_800);
    assert_eq!(local.abbreviation, "+1030");
    assert!(!local.daylight_saving);
    // Local 2024-04-07 01:45:00 happens twice: 2024-04-06 14:45:00 UTC at
    // +11:00 first, then 2024-04-06 15:15:00 UTC at +10:30.
    assert_eq!(
        lord_howe.to_utc(date_time(2024, 4, 7, 1, 45, 0)),
        LocalToUtc::Ambiguous {
            earlier: 1_712_414_700,
            later: 1_712_416_500
        }
    );

    // The daylight saving period crosses New Year: 2025-01-01 00:00:00 UTC is
    // 2025-01-01 11:00:00 at +11:00, inside the period that started in
    // October 2024.
    let local = lord_howe.from_utc(1_735_689_600); // 2025-01-01 00:00:00 UTC
    assert_eq!(local.date_time, date_time(2025, 1, 1, 11, 0, 0));
    assert_eq!(local.offset_seconds, 39_600);
    assert!(local.daylight_saving);
}

#[test]
fn america_santiago_midnight_transition_rolls_the_date() {
    // `<-04>4<-03>,M9.1.6/24,M4.1.6/24`: standard time is UTC-4, daylight
    // saving time is UTC-3, and both transitions are at 24:00, that is at
    // 00:00 of the next day, so the local date changes inside the gap and
    // inside the overlap. The rules are southern hemisphere: daylight saving
    // starts on the first Saturday of September and ends on the first
    // Saturday of April.
    let santiago = TimeZone::parse("<-04>4<-03>,M9.1.6/24,M4.1.6/24").unwrap();
    assert_eq!(santiago.standard_abbreviation(), "-04");
    assert_eq!(santiago.standard_offset_seconds(), -14_400);
    assert_eq!(santiago.daylight_saving_abbreviation(), Some("-03"));
    assert_eq!(santiago.daylight_saving_offset_seconds(), Some(-10_800));

    // Winter (July): 2024-07-15 12:00:00 UTC is 08:00:00 at -04:00.
    let local = santiago.from_utc(1_721_044_800);
    assert_eq!(local.date_time, date_time(2024, 7, 15, 8, 0, 0));
    assert_eq!(local.offset_seconds, -14_400);
    assert_eq!(local.abbreviation, "-04");
    assert!(!local.daylight_saving);

    // Summer (January): 2024-01-15 12:00:00 UTC is 09:00:00 at -03:00.
    let local = santiago.from_utc(1_705_320_000);
    assert_eq!(local.date_time, date_time(2024, 1, 15, 9, 0, 0));
    assert_eq!(local.offset_seconds, -10_800);
    assert_eq!(local.abbreviation, "-03");
    assert!(local.daylight_saving);

    // Spring gap: the first Saturday of September 2024 is September 7, and
    // 24:00 on September 7 is 2024-09-08 00:00:00 local standard time (-04:00),
    // that is 2024-09-08 04:00:00 UTC. The clock jumps from 2024-09-07
    // 23:59:59 to 2024-09-08 01:00:00, so the date rolls over inside the gap
    // and local 2024-09-08 00:00:00 to 00:59:59 does not exist.
    let start_utc = 1_725_768_000; // 2024-09-08 04:00:00 UTC
    let local = santiago.from_utc(start_utc - 1);
    assert_eq!(local.date_time, date_time(2024, 9, 7, 23, 59, 59));
    assert_eq!(local.offset_seconds, -14_400);
    assert_eq!(local.abbreviation, "-04");
    let local = santiago.from_utc(start_utc);
    assert_eq!(local.date_time, date_time(2024, 9, 8, 1, 0, 0));
    assert_eq!(local.offset_seconds, -10_800);
    assert_eq!(local.abbreviation, "-03");
    assert!(local.daylight_saving);
    assert_eq!(
        santiago.to_utc(date_time(2024, 9, 8, 0, 30, 0)),
        LocalToUtc::Nonexistent
    );
    assert_eq!(
        santiago.to_utc(date_time(2024, 9, 8, 1, 0, 0)),
        LocalToUtc::Unique(start_utc)
    );

    // Autumn overlap: the first Saturday of April 2024 is April 6, and 24:00
    // on April 6 is 2024-04-07 00:00:00 local daylight saving time (-03:00),
    // that is 2024-04-07 03:00:00 UTC. The clock goes back from 2024-04-06
    // 23:59:59 to 2024-04-06 23:00:00, so the local date rolls back inside
    // the overlap and local 2024-04-06 23:00:00 to 23:59:59 happens twice.
    let end_utc = 1_712_458_800; // 2024-04-07 03:00:00 UTC
    let local = santiago.from_utc(end_utc - 1);
    assert_eq!(local.date_time, date_time(2024, 4, 6, 23, 59, 59));
    assert_eq!(local.offset_seconds, -10_800);
    assert_eq!(local.abbreviation, "-03");
    assert!(local.daylight_saving);
    let local = santiago.from_utc(end_utc);
    assert_eq!(local.date_time, date_time(2024, 4, 6, 23, 0, 0));
    assert_eq!(local.offset_seconds, -14_400);
    assert_eq!(local.abbreviation, "-04");
    assert!(!local.daylight_saving);
    // Local 2024-04-06 23:30:00 happens twice: 2024-04-07 02:30:00 UTC at
    // -03:00 first, then 2024-04-07 03:30:00 UTC at -04:00.
    assert_eq!(
        santiago.to_utc(date_time(2024, 4, 6, 23, 30, 0)),
        LocalToUtc::Ambiguous {
            earlier: 1_712_457_000,
            later: 1_712_460_600
        }
    );
}

#[test]
fn pacific_chatham_quarter_hour_offsets() {
    // `<+1245>-12:45<+1345>,M9.5.0/2:45,M4.1.0/3:45`: standard time is
    // UTC+12:45 (45_900 seconds), daylight saving time is UTC+13:45 (49_500
    // seconds). The rules are southern hemisphere: daylight saving starts on
    // the last Sunday of September at 02:45 local standard time and ends on
    // the first Sunday of April at 03:45 local daylight saving time.
    let chatham = TimeZone::parse("<+1245>-12:45<+1345>,M9.5.0/2:45,M4.1.0/3:45").unwrap();
    assert_eq!(chatham.standard_abbreviation(), "+1245");
    assert_eq!(chatham.standard_offset_seconds(), 45_900);
    assert_eq!(chatham.daylight_saving_abbreviation(), Some("+1345"));
    assert_eq!(chatham.daylight_saving_offset_seconds(), Some(49_500));

    // Winter (July): 2024-07-15 12:00:00 UTC is 2024-07-16 00:45:00 at
    // +12:45, the date rolls forward because the offset passes midnight.
    let local = chatham.from_utc(1_721_044_800);
    assert_eq!(local.date_time, date_time(2024, 7, 16, 0, 45, 0));
    assert_eq!(local.offset_seconds, 45_900);
    assert_eq!(local.abbreviation, "+1245");
    assert!(!local.daylight_saving);

    // Summer (January): 2024-01-15 12:00:00 UTC is 2024-01-16 01:45:00 at
    // +13:45.
    let local = chatham.from_utc(1_705_320_000);
    assert_eq!(local.date_time, date_time(2024, 1, 16, 1, 45, 0));
    assert_eq!(local.offset_seconds, 49_500);
    assert_eq!(local.abbreviation, "+1345");
    assert!(local.daylight_saving);

    // Spring gap: the last Sunday of September 2024 is September 29, so
    // daylight saving starts at 2024-09-29 02:45:00 local standard time
    // (+12:45), that is 2024-09-28 14:00:00 UTC. The clock jumps from 02:45:00
    // to 03:45:00, so local 2024-09-29 02:45:00 to 03:44:59 does not exist.
    let start_utc = 1_727_532_000; // 2024-09-28 14:00:00 UTC
    let local = chatham.from_utc(start_utc - 1);
    assert_eq!(local.date_time, date_time(2024, 9, 29, 2, 44, 59));
    assert_eq!(local.offset_seconds, 45_900);
    assert_eq!(local.abbreviation, "+1245");
    let local = chatham.from_utc(start_utc);
    assert_eq!(local.date_time, date_time(2024, 9, 29, 3, 45, 0));
    assert_eq!(local.offset_seconds, 49_500);
    assert_eq!(local.abbreviation, "+1345");
    assert!(local.daylight_saving);
    assert_eq!(
        chatham.to_utc(date_time(2024, 9, 29, 3, 0, 0)),
        LocalToUtc::Nonexistent
    );
    assert_eq!(
        chatham.to_utc(date_time(2024, 9, 29, 3, 45, 0)),
        LocalToUtc::Unique(start_utc)
    );

    // Autumn overlap: the first Sunday of April 2024 is April 7, so daylight
    // saving ends at 2024-04-07 03:45:00 local daylight saving time (+13:45),
    // that is 2024-04-06 14:00:00 UTC. The clock goes back from 03:45:00 to
    // 02:45:00, so local 2024-04-07 02:45:00 to 03:44:59 happens twice.
    let end_utc = 1_712_412_000; // 2024-04-06 14:00:00 UTC
    let local = chatham.from_utc(end_utc - 1);
    assert_eq!(local.date_time, date_time(2024, 4, 7, 3, 44, 59));
    assert_eq!(local.offset_seconds, 49_500);
    assert_eq!(local.abbreviation, "+1345");
    assert!(local.daylight_saving);
    let local = chatham.from_utc(end_utc);
    assert_eq!(local.date_time, date_time(2024, 4, 7, 2, 45, 0));
    assert_eq!(local.offset_seconds, 45_900);
    assert_eq!(local.abbreviation, "+1245");
    assert!(!local.daylight_saving);
    // Local 2024-04-07 03:00:00 happens twice: 2024-04-06 13:15:00 UTC at
    // +13:45 first, then 2024-04-06 14:15:00 UTC at +12:45.
    assert_eq!(
        chatham.to_utc(date_time(2024, 4, 7, 3, 0, 0)),
        LocalToUtc::Ambiguous {
            earlier: 1_712_409_300,
            later: 1_712_412_900
        }
    );
}
