#![no_main]

use crash::{HEADER_SIZE, Limits, Record, ResetReason, Writer, complete_reset_reason};
use libfuzzer_sys::fuzz_target;

/// CRC-32 (IEEE 802.3), the record checksum.
fn checksum(bytes: &[u8]) -> u32 {
    let mut checksum = u32::MAX;
    for &byte in bytes {
        checksum ^= u32::from(byte);
        for _ in 0..8 {
            checksum = (checksum >> 1) ^ (0xEDB8_8320 & 0u32.wrapping_sub(checksum & 1));
        }
    }
    !checksum
}

/// Limits large enough that a rewritten record is never truncated.
const UNBOUNDED: Limits = Limits {
    frames: u8::MAX,
    message: u16::MAX,
    stack: u16::MAX,
    log_tail: u16::MAX,
};

// The XCR1 crash record reader on a retained slot or a crash file read back
// after a reset. The first byte selects repairs that the harness applies
// before the read, so the fuzzer gets past the length and checksum checks:
// bit 0 writes the length that the header fields give, bit 1 writes the
// checksum. A record that reads back writes again to the same fields.
fuzz_target!(|data: &[u8]| {
    let Some((&control, bytes)) = data.split_first() else {
        return;
    };
    let mut bytes = bytes.to_vec();
    if bytes.len() >= HEADER_SIZE {
        if control & 1 != 0 {
            let length = HEADER_SIZE
                + usize::from(bytes[219]) * 8
                + usize::from(u16::from_le_bytes([bytes[220], bytes[221]]))
                + usize::from(u16::from_le_bytes([bytes[222], bytes[223]]))
                + usize::from(u16::from_le_bytes([bytes[224], bytes[225]]));
            bytes[12..16].copy_from_slice(&(length as u32).to_le_bytes());
        }
        if control & 2 != 0 {
            let length = (u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize)
                .clamp(8, bytes.len());
            let sum = checksum(&bytes[8..length]);
            bytes[4..8].copy_from_slice(&sum.to_le_bytes());
        }
    }

    let Ok(record) = Record::read(&bytes) else {
        return;
    };
    let length = record.bytes().len();
    assert!(length >= HEADER_SIZE && length <= bytes.len());
    let frames: Vec<u64> = record.frames().collect();

    let mut output = vec![0; length];
    let mut writer =
        Writer::new(&mut output, &record.header, UNBOUNDED).expect("slot holds a header");
    for &frame in &frames {
        assert!(
            writer.push_frame(frame),
            "frame truncated in a slot of the same size"
        );
    }
    let log_tail = record.log_tail.as_bytes();
    let written = writer.finish(
        format_args!("{}", record.message),
        record.stack_window,
        |log| {
            log[..log_tail.len()].copy_from_slice(log_tail);
            Some(log_tail.len())
        },
    );
    let rewritten = Record::read(written).expect("a rewritten record reads back");
    assert_eq!(
        rewritten.header, record.header,
        "header changed in the round trip"
    );
    assert_eq!(rewritten.message, record.message);
    assert_eq!(rewritten.stack_window, record.stack_window);
    assert_eq!(rewritten.log_tail, record.log_tail);
    assert!(rewritten.frames().eq(frames.iter().copied()));

    let mut completed = bytes.clone();
    let completed_length = complete_reset_reason(&mut completed, ResetReason::Watchdog, 7)
        .expect("a valid record accepts a reset reason");
    assert_eq!(completed_length, length);
    let completed = Record::read(&completed).expect("a completed record reads back");
    if record.header.reset_reason == ResetReason::Unknown {
        assert_eq!(completed.header.reset_reason, ResetReason::Watchdog);
    } else {
        assert_eq!(completed.header, record.header);
    }
});
