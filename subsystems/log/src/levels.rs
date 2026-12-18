//! The run-time levels of the console and of the ring.

use core::sync::atomic::Ordering;

use portable_atomic::AtomicU8;

use crate::{Level, LevelFilter, LoggerTrait, ring};

static CONSOLE: AtomicU8 = AtomicU8::new(LevelFilter::Information as u8);
static RING: AtomicU8 = AtomicU8::new(LevelFilter::Information as u8);

fn load(level: &AtomicU8) -> LevelFilter {
    LevelFilter::ALL[usize::from(level.load(Ordering::Relaxed))]
}

/// The level of the console, which is the installed [`LoggerTrait`].
///
/// At [`initialize`](crate::initialize), it is the most verbose level that
/// [`LoggerTrait::enabled`] of the logger accepts. From then on, this level
/// decides what the logger receives.
pub fn console_level() -> LevelFilter {
    load(&CONSOLE)
}

/// Sets the level of the console.
pub fn set_console_level(level: LevelFilter) {
    set(&CONSOLE, level);
}

/// The level of the ring. It is `information` at boot.
pub fn ring_level() -> LevelFilter {
    load(&RING)
}

/// Sets the level of the ring.
pub fn set_ring_level(level: LevelFilter) {
    set(&RING, level);
}

fn set(destination: &AtomicU8, level: LevelFilter) {
    destination.store(level as u8, Ordering::Relaxed);
    apply_ceiling();
}

pub(crate) fn set_console_default(logger: &dyn LoggerTrait) {
    let level = Level::ALL
        .into_iter()
        .rev()
        .find(|&level| logger.enabled(level))
        .map_or(LevelFilter::Off, LevelFilter::from);
    CONSOLE.store(level as u8, Ordering::Relaxed);
}

/// Sets the maximum level of the `log` crate to the most verbose level of an
/// output, so that a call for a disabled level costs one atomic load.
pub(crate) fn apply_ceiling() {
    critical_section::with(|_| {
        let ring = if ring::is_installed() {
            ring_level()
        } else {
            LevelFilter::Off
        };
        crate::set_max_level(to_external(console_level().max(ring)));
    });
}

fn to_external(filter: LevelFilter) -> log_external::LevelFilter {
    match filter {
        LevelFilter::Off => log_external::LevelFilter::Off,
        LevelFilter::Error => log_external::LevelFilter::Error,
        LevelFilter::Warning => log_external::LevelFilter::Warn,
        LevelFilter::Information => log_external::LevelFilter::Info,
        LevelFilter::Debug => log_external::LevelFilter::Debug,
        LevelFilter::Trace => log_external::LevelFilter::Trace,
    }
}
