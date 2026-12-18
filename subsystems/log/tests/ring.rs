//! The ring buffer, its readers, the run-time levels and the snapshot.
//!
//! The ring and the logger are global, so one test runs the steps in order.

use core::fmt;
use core::time::Duration;
use std::sync::Mutex;

use log::ring::{self, LINE_CAPACITY, RingBuffer};
use log::{Level, LevelFilter, LoggerTrait, Record};

static RING: RingBuffer<256> = RingBuffer::new();
static CONSOLE: Console = Console(Mutex::new(Vec::new()));

/// Keeps the messages that reach the console.
struct Console(Mutex<Vec<String>>);

impl LoggerTrait for Console {
    fn enabled(&self, level: Level) -> bool {
        level <= LevelFilter::Warning
    }

    fn write(&self, _: fmt::Arguments) {}

    fn log(&self, record: &Record) {
        self.0.lock().unwrap().push(record.arguments.to_string());
    }
}

fn now() -> Duration {
    Duration::from_millis(12_345)
}

fn console() -> Vec<String> {
    std::mem::take(&mut CONSOLE.0.lock().unwrap())
}

fn read_all(reader: &mut ring::Reader, chunk: usize) -> String {
    let mut bytes = Vec::new();
    let mut buffer = vec![0; chunk];
    loop {
        let count = ring::read(reader, &mut buffer);
        if count == 0 {
            return String::from_utf8(bytes).unwrap();
        }
        bytes.extend_from_slice(&buffer[..count]);
    }
}

fn snapshot(capacity: usize) -> String {
    let mut output = vec![0; capacity];
    let length = log::snapshot_tail(&mut output).unwrap();
    String::from_utf8(output[..length].to_vec()).unwrap()
}

#[test]
fn ring_keeps_lines_and_levels_filter_each_output() {
    // Without a ring, there is nothing to read.
    assert_eq!(snapshot(64), "");
    assert_eq!(ring::read(&mut ring::reader(), &mut [0; 64]), 0);

    assert!(ring::install(&RING, now));
    assert!(!ring::install(&RING, now));
    log::initialize(&CONSOLE).unwrap();
    // The logger's own filter is the console level at boot.
    assert_eq!(log::console_level(), LevelFilter::Warning);
    assert_eq!(log::ring_level(), LevelFilter::Information);

    let mut reader = ring::reader();
    log::information!(target: "boot", "Started");
    log::warning!(target: "disk", "Line one\nline two\x1b[31m");
    log::debug!(target: "boot", "Not kept");
    assert_eq!(console(), ["Line one\nline two\x1b[31m"]);
    let expected = "[12.345] information boot: Started\n\
                    [12.345] warning disk: Line one line two [31m\n";
    assert_eq!(snapshot(256), expected);
    // A one byte buffer gives the same bytes.
    assert_eq!(read_all(&mut reader.clone(), 1), expected);
    assert_eq!(read_all(&mut reader, 256), expected);
    // A buffer that ends inside the second line returns the first one only.
    let mut buffer = [0; 40];
    let count = ring::read(&mut ring::reader(), &mut buffer);
    assert_eq!(&buffer[..count], b"[12.345] information boot: Started\n");

    // The snapshot holds whole lines only.
    let second = "[12.345] warning disk: Line one line two [31m\n";
    assert_eq!(snapshot(second.len()), second);
    assert_eq!(snapshot(expected.len() - 1), second);
    assert_eq!(snapshot(second.len() - 1), "");

    // The levels change at run time.
    log::set_console_level(LevelFilter::Debug);
    log::set_ring_level(LevelFilter::Error);
    log::debug!(target: "boot", "Console only");
    assert_eq!(console(), ["Console only"]);
    assert_eq!(read_all(&mut reader, 256), "");
    log::set_console_level(LevelFilter::Off);
    log::set_ring_level(LevelFilter::Trace);
    log::trace!(target: "boot", "Ring only");
    assert!(console().is_empty());
    assert_eq!(
        read_all(&mut reader, 256),
        "[12.345] trace boot: Ring only\n"
    );

    // A full ring drops the oldest lines and tells a reader that fell behind.
    for index in 0..20 {
        log::error!(target: "loop", "Message {index:02}");
    }
    let text = read_all(&mut reader, 256);
    let mut lines = text.lines();
    let lost: usize = lines
        .next()
        .and_then(|line| line.strip_prefix('('))
        .and_then(|line| line.strip_suffix(" log messages lost)"))
        .unwrap()
        .parse()
        .unwrap();
    let kept: Vec<&str> = lines.collect();
    assert_eq!(lost + kept.len(), 20);
    assert_eq!(
        kept.last().copied(),
        Some("[12.345] error loop: Message 19")
    );
    assert_eq!(snapshot(256).lines().collect::<Vec<_>>(), kept);
    // The notice survives a one byte buffer.
    let mut late = ring::Reader::default();
    assert!(read_all(&mut late, 1).starts_with('('));

    // A reader in the middle of a dropped line gets the notice on a new line.
    let mut middle = ring::reader();
    assert_eq!(ring::read(&mut middle, &mut [0; 1]), 1);
    for index in 0..20 {
        log::error!(target: "loop", "Message {index:02}");
    }
    assert!(read_all(&mut middle, 1).starts_with("\n("));
    read_all(&mut reader, 256);

    // A notice that new drops interrupt starts again on its own line.
    let mut slow = ring::reader();
    for index in 0..20 {
        log::error!(target: "loop", "Message {index:02}");
    }
    assert_eq!(ring::read(&mut slow, &mut [0; 4]), 4);
    for index in 0..20 {
        log::error!(target: "loop", "Message {index:02}");
    }
    let text = read_all(&mut slow, 256);
    assert!(text.starts_with("\n("), "{text:?}");
    read_all(&mut reader, 256);

    // A long message is cut at a character boundary.
    log::error!(target: "long", "{}", "é".repeat(200));
    let text = read_all(&mut reader, 256);
    assert!(text.len() <= LINE_CAPACITY);
    assert!(text.ends_with("é…\n"), "{text:?}");

    ring::clear();
    assert_eq!(snapshot(256), "");
    assert_eq!(ring::read(&mut ring::reader(), &mut [0; 64]), 0);
}
