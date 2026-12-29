//! Host model of the retained crash slot across a reset.
//!
//! A board keeps the record slot and the boot guard in memory that a reset does
//! not clear. The model keeps only those bytes between boots, so a test cannot
//! rely on any other state. The boot sequence matches the one that the
//! Espressif firmware runs: complete the reset reason of a valid record, or
//! synthesize a record for a watchdog reset, and release the slot after the
//! report is durable.

use crash::{
    Architecture, BOOT_GUARD_SIZE, BootGuard, CRASH_LOOP_LIMIT, ESPRESSIF_RECORD_CAPACITY, Header,
    Limits, RawWriter, Record, RecordKind, ResetReason, Writer, complete_reset_reason, invalidate,
};

const WATCHDOG_RAW_REASON: u32 = 0x10;
const SOFTWARE_RAW_REASON: u32 = 0x03;

/// Bytes that survive a reset.
#[derive(Clone)]
struct Retained {
    slot: [u8; ESPRESSIF_RECORD_CAPACITY],
    guard: [u8; BOOT_GUARD_SIZE],
}

impl Retained {
    /// Memory content after a power-on reset. Real RAM holds unspecified bytes.
    fn after_power_on() -> Self {
        Self {
            slot: [0xA5; ESPRESSIF_RECORD_CAPACITY],
            guard: [0xA5; BOOT_GUARD_SIZE],
        }
    }

    /// Keep the retained bytes and drop every other piece of state.
    fn reset(&self) -> Self {
        self.clone()
    }

    fn panic(&mut self, message: &str) {
        let consecutive_crashes = BootGuard::new(&mut self.guard).record_crash();
        let header = Header {
            consecutive_crashes,
            task_name: "Shell",
            target_name: "test-board",
            firmware_version: "0.1.0",
            program_counter: 0x4200_1234,
            ..Header::new(RecordKind::KernelPanic, Architecture::XtensaEsp32S3)
        };
        let mut writer = Writer::new(&mut self.slot, &header, Limits::ESPRESSIF).unwrap();
        assert!(writer.push_frame(0x4200_1000));
        assert!(writer.push_frame(0x4200_2000));
        writer.finish(format_args!("{message}"), &[1, 2, 3, 4], |_| Some(0));
    }

    /// Run the early boot sequence and return the report, if any.
    fn boot(&mut self, reason: ResetReason, raw_reason: u32) -> Option<Vec<u8>> {
        if let Ok(length) = complete_reset_reason(&mut self.slot, reason, raw_reason) {
            return Some(self.slot[..length].to_vec());
        }
        if reason != ResetReason::Watchdog {
            return None;
        }
        let consecutive_crashes = BootGuard::new(&mut self.guard).record_crash();
        let header = Header {
            reset_reason: reason,
            raw_reset_reason: raw_reason,
            consecutive_crashes,
            target_name: "test-board",
            ..Header::new(RecordKind::WatchdogReset, Architecture::XtensaEsp32S3)
        };
        let record = Writer::new(&mut self.slot, &header, Limits::ESPRESSIF)
            .unwrap()
            .finish(format_args!("Watchdog reset"), &[], |_| Some(0));
        Some(record.to_vec())
    }

    /// Release the slot after the report is durable in storage.
    fn release(&mut self) {
        invalidate(self.slot.first_chunk_mut().unwrap());
    }
}

#[test]
fn panic_record_survives_a_reset_and_is_released_once() {
    let mut memory = Retained::after_power_on();
    assert!(memory.boot(ResetReason::PowerOn, 1).is_none());

    memory.panic("index out of bounds");
    let mut memory = memory.reset();
    let bytes = memory
        .boot(ResetReason::SoftwareReset, SOFTWARE_RAW_REASON)
        .unwrap();
    let report = Record::read(&bytes).unwrap();
    assert_eq!(report.header.kind, RecordKind::KernelPanic);
    assert_eq!(report.header.reset_reason, ResetReason::SoftwareReset);
    assert_eq!(report.header.raw_reset_reason, SOFTWARE_RAW_REASON);
    assert_eq!(report.header.consecutive_crashes, 1);
    assert_eq!(report.header.task_name, "Shell");
    assert_eq!(report.header.program_counter, 0x4200_1234);
    assert_eq!(report.message, "index out of bounds");
    assert!(report.frames().eq([0x4200_1000, 0x4200_2000]));
    assert_eq!(report.stack_window, [1, 2, 3, 4]);

    // A reset before the release must not lose the report.
    let mut memory = memory.reset();
    assert_eq!(
        memory.boot(ResetReason::SoftwareReset, SOFTWARE_RAW_REASON),
        Some(bytes)
    );

    memory.release();
    let mut memory = memory.reset();
    assert!(
        memory
            .boot(ResetReason::SoftwareReset, SOFTWARE_RAW_REASON)
            .is_none()
    );
}

#[test]
fn reset_reason_in_the_record_is_not_overwritten() {
    let mut memory = Retained::after_power_on();
    let header = Header {
        reset_reason: ResetReason::BrownOut,
        raw_reset_reason: 7,
        ..Header::new(RecordKind::KernelPanic, Architecture::XtensaEsp32S3)
    };
    Writer::new(&mut memory.slot, &header, Limits::ESPRESSIF)
        .unwrap()
        .finish(format_args!("Panic"), &[], |_| Some(0));
    let bytes = memory
        .reset()
        .boot(ResetReason::Watchdog, WATCHDOG_RAW_REASON)
        .unwrap();
    let report = Record::read(&bytes).unwrap();
    assert_eq!(report.header.reset_reason, ResetReason::BrownOut);
    assert_eq!(report.header.raw_reset_reason, 7);
}

#[test]
fn record_written_through_the_raw_writer_survives_a_reset() {
    let mut memory = Retained::after_power_on();
    let header = Header {
        task_name: "Other core",
        ..Header::new(RecordKind::KernelPanic, Architecture::XtensaEsp32S3)
    };
    // SAFETY: The slot is exclusively owned by this test and outlives the writer.
    let mut writer = unsafe {
        RawWriter::new(
            memory.slot.as_mut_ptr(),
            memory.slot.len(),
            &header,
            Limits::ESPRESSIF,
        )
    }
    .unwrap();
    assert!(writer.push_frame(0x4200_3000));
    writer.finish_with_stack(
        format_args!("Panic on the second core"),
        0,
        |_, _| {},
        |_, _| None,
    );

    let bytes = memory.reset().boot(ResetReason::SoftwareReset, 3).unwrap();
    let report = Record::read(&bytes).unwrap();
    assert_eq!(report.message, "Panic on the second core");
    assert_eq!(report.header.task_name, "Other core");
    assert!(report.frames().eq([0x4200_3000]));
}

#[test]
fn reset_during_a_write_leaves_no_record() {
    let mut memory = Retained::after_power_on();
    memory.panic("First panic");
    let header = Header::new(RecordKind::KernelPanic, Architecture::XtensaEsp32S3);
    // The writer clears the magic first and sets it last. Leave the scope
    // before `finish` to model a reset in between.
    {
        let mut writer = Writer::new(&mut memory.slot, &header, Limits::ESPRESSIF).unwrap();
        assert!(writer.push_frame(1));
    }

    let mut memory = memory.reset();
    assert!(Record::read(&memory.slot).is_err());
    assert!(
        memory
            .boot(ResetReason::SoftwareReset, SOFTWARE_RAW_REASON)
            .is_none()
    );
}

#[test]
fn a_changed_byte_rejects_the_record() {
    let mut memory = Retained::after_power_on();
    memory.panic("Panic with a long enough message to cover every region");
    let length = Record::read(&memory.slot).unwrap().bytes().len();
    // Miri is far slower: it changes a part of the bytes only.
    let step = if cfg!(miri) { 13 } else { 1 };
    for index in (0..length).step_by(step) {
        let mut damaged = memory.reset();
        damaged.slot[index] ^= 0x01;
        assert!(
            Record::read(&damaged.slot).is_err(),
            "byte {index} of {length} is not covered by the checksum"
        );
        assert!(
            damaged
                .boot(ResetReason::SoftwareReset, SOFTWARE_RAW_REASON)
                .is_none()
        );
    }
}

#[test]
fn a_record_cut_short_is_rejected() {
    let mut memory = Retained::after_power_on();
    memory.panic("Panic");
    let length = Record::read(&memory.slot).unwrap().bytes().len();
    for kept in [0, 3, 4, 100, 255, 256, length - 1] {
        assert!(
            Record::read(&memory.slot[..kept]).is_err(),
            "{kept} bytes were accepted"
        );
    }
}

#[test]
fn memory_after_power_on_holds_no_record_and_no_crash_count() {
    for fill in [0x00, 0xFF, 0xA5] {
        let mut memory = Retained {
            slot: [fill; ESPRESSIF_RECORD_CAPACITY],
            guard: [fill; BOOT_GUARD_SIZE],
        };
        assert!(Record::read(&memory.slot).is_err());
        assert_eq!(BootGuard::new(&mut memory.guard).consecutive_crashes(), 0);
        assert!(memory.boot(ResetReason::PowerOn, 1).is_none());
    }
}

#[test]
fn watchdog_reset_without_a_record_produces_a_watchdog_record() {
    let mut memory = Retained::after_power_on();
    let bytes = memory
        .boot(ResetReason::Watchdog, WATCHDOG_RAW_REASON)
        .unwrap();
    let report = Record::read(&bytes).unwrap();
    assert_eq!(report.header.kind, RecordKind::WatchdogReset);
    assert_eq!(report.header.reset_reason, ResetReason::Watchdog);
    assert_eq!(report.header.raw_reset_reason, WATCHDOG_RAW_REASON);
    assert_eq!(report.header.consecutive_crashes, 1);
    assert_eq!(report.message, "Watchdog reset");
    assert_eq!(report.frames().len(), 0);
}

#[test]
fn crash_count_grows_across_resets_until_the_boot_is_stable() {
    let mut memory = Retained::after_power_on();
    for expected in 1..=CRASH_LOOP_LIMIT {
        memory.panic("Panic");
        memory = memory.reset();
        let bytes = memory
            .boot(ResetReason::SoftwareReset, SOFTWARE_RAW_REASON)
            .unwrap();
        assert_eq!(
            Record::read(&bytes).unwrap().header.consecutive_crashes,
            expected
        );
        memory.release();
    }
    BootGuard::new(&mut memory.guard).mark_stable();
    memory = memory.reset();
    memory.panic("Panic");
    let bytes = memory
        .reset()
        .boot(ResetReason::SoftwareReset, SOFTWARE_RAW_REASON)
        .unwrap();
    assert_eq!(Record::read(&bytes).unwrap().header.consecutive_crashes, 1);
}
