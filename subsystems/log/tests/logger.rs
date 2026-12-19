//! The logger without the ring buffer: initialization, filtering and the snapshot.
//!
//! The logger is global, so one test runs the steps in order.

use core::fmt;
use std::sync::Mutex;

use log::{Level, LevelFilter, LoggerTrait, Record};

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

static CONSOLE: Console = Console(Mutex::new(Vec::new()));

fn console() -> Vec<String> {
    std::mem::take(&mut CONSOLE.0.lock().unwrap())
}

#[test]
fn logger_filters_and_snapshot_without_the_ring() {
    // Without the ring buffer, the snapshot is always empty.
    let mut output = [0; 64];
    assert_eq!(log::snapshot_tail(&mut output), Some(0));

    assert!(!log::is_initialized());
    log::initialize(&CONSOLE).unwrap();
    assert!(log::is_initialized());

    // The logger's own filter decides what passes: error and warning only.
    log::error!(target: "test", "Error message");
    log::warning!(target: "test", "Warning message");
    log::information!(target: "test", "Information message");
    log::debug!(target: "test", "Debug message");
    assert_eq!(console(), ["Error message", "Warning message"]);

    // The snapshot stays empty: there is no ring.
    assert_eq!(log::snapshot_tail(&mut output), Some(0));

    // A second initialize reports the error through the logger.
    log::initialize(&CONSOLE).unwrap();
    assert_eq!(console(), ["Logger has already been initialized"]);

    // The snapshot stays empty after the second initialize too.
    assert_eq!(log::snapshot_tail(&mut output), Some(0));
}
