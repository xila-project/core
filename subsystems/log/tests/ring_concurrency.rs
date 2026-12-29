//! Several writers, snapshots and a slow reader on a small ring at once.

use core::fmt;
use core::time::Duration;
use std::sync::Barrier;
use std::thread;

use log::ring::{self, RingBuffer};
use log::{Level, LoggerTrait};

const WRITERS: usize = 3;
// Miri is far slower, and its checks need only a few overlaps.
const LINES: usize = if cfg!(miri) { 40 } else { 20_000 };

static RING: RingBuffer<256> = RingBuffer::new();

/// A console that takes nothing.
struct Quiet;

impl LoggerTrait for Quiet {
    fn enabled(&self, _: Level) -> bool {
        false
    }

    fn write(&self, _: fmt::Arguments) {}
}

fn message(writer: usize, index: usize) -> String {
    format!("writer {writer} line {index:05} {:x<1$}", "", index % 40)
}

/// Whether `line` is one whole record, not a part or a mix of records.
fn is_record(line: &str) -> bool {
    let Some(text) = line.strip_prefix("[0.000] information stress: writer ") else {
        return false;
    };
    let mut words = text.split(' ');
    let (Some(writer), Some("line"), Some(index)) = (words.next(), words.next(), words.next())
    else {
        return false;
    };
    let (Ok(writer), Ok(index)) = (writer.parse::<usize>(), index.parse::<usize>()) else {
        return false;
    };
    writer < WRITERS && index < LINES && line.ends_with(&message(writer, index))
}

fn is_notice(line: &str) -> bool {
    line.strip_prefix('(')
        .and_then(|line| line.strip_suffix(" log messages lost)"))
        .is_some_and(|count| count.parse::<u32>().is_ok())
}

#[test]
fn concurrent_writers_leave_whole_lines() {
    assert!(ring::install(&RING, || Duration::ZERO));
    log::initialize(&Quiet).unwrap();

    // The writers start when the checks below start.
    let start = Barrier::new(WRITERS + 1);
    let mut snapshot = [0; 256];
    thread::scope(|scope| {
        let writers: Vec<_> = (0..WRITERS)
            .map(|writer| {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    for index in 0..LINES {
                        log::information!(target: "stress", "{}", message(writer, index));
                    }
                })
            })
            .collect();

        let mut reader = ring::reader();
        // The part of the reader's output that has no line feed yet.
        let mut pending = Vec::new();
        // The reader got a part of a line, so only a loss notice can follow.
        let mut cut = false;
        let mut records = 0;
        start.wait();
        loop {
            let done = writers.iter().all(|writer| writer.is_finished());

            if let Some(length) = log::snapshot_tail(&mut snapshot) {
                let text = core::str::from_utf8(&snapshot[..length]).unwrap();
                assert!(text.is_empty() || text.ends_with('\n'), "{text:?}");
                assert!(text.lines().all(is_record), "{text:?}");
            }

            // A buffer shorter than a line and than a notice.
            let mut buffer = [0; 7];
            let count = ring::read(&mut reader, &mut buffer);
            pending.extend_from_slice(&buffer[..count]);
            while let Some(end) = pending.iter().position(|&byte| byte == b'\n') {
                let line = String::from_utf8(pending.drain(..=end).collect()).unwrap();
                let line = line.trim_end_matches('\n');
                if is_notice(line) {
                    cut = false;
                } else if is_record(line) {
                    assert!(!cut, "a record follows a cut line: {line:?}");
                    records += 1;
                } else {
                    assert!(line.starts_with('[') || line.starts_with('('), "{line:?}");
                    cut = true;
                }
            }

            if done && count == 0 {
                break;
            }
        }
        assert!(!cut && pending.is_empty());
        assert!(records > 0);
    });
    let length = log::snapshot_tail(&mut snapshot).unwrap();
    assert!(length > 0);
}
