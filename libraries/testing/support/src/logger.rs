//! A logger that prints errors, warnings and information to standard output,
//! and checks that exercise any [`LoggerTrait`] implementation.

use core::{cell::Cell, fmt};
use log::{Level, LoggerTrait, Record};

std::thread_local! {
    static WARNINGS: Cell<usize> = const { Cell::new(0) };
}

/// The number of warnings that the calling thread gave to [`Logger`]. A test can
/// thus check that the code that it runs writes no warning.
pub fn warning_count() -> usize {
    WARNINGS.get()
}

pub struct Logger;

/// The output of [`Logger`], with the record format of [`LoggerTrait::log`].
struct Console;

impl LoggerTrait for Console {
    fn enabled(&self, level: Level) -> bool {
        Logger.enabled(level)
    }

    fn write(&self, arguments: fmt::Arguments) {
        Logger.write(arguments);
    }
}

impl LoggerTrait for Logger {
    fn log(&self, record: &Record) {
        if record.level == Level::Warning {
            WARNINGS.set(WARNINGS.get() + 1);
        }
        Console.log(record);
    }

    fn enabled(&self, level: Level) -> bool {
        matches!(level, Level::Error | Level::Warning | Level::Information)
    }

    fn write(&self, arguments: fmt::Arguments) {
        std::println!("{arguments}");
    }
}

/// Writes five numbered messages through `logger`.
pub fn test_write(logger: &impl LoggerTrait) {
    for number in 0..5 {
        logger.write(format_args!("Test message number {number}"));
    }
}

/// Logs one message at every level through `logger`.
pub fn test_log(logger: &impl LoggerTrait) {
    for level in Level::ALL {
        logger.log(&Record {
            level,
            target: "test_target",
            arguments: format_args!("Test {level} message"),
        });
    }
}

/// Flushes `logger`.
pub fn test_flush(logger: &impl LoggerTrait) {
    logger.flush();
}
