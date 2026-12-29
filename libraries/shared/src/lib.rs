//! Small types and helpers that other Xila crates share.
//!
//! The crate provides [`PlainData`] and [`AnyByLayout`] for raw payloads, helpers for
//! byte slices, unit formatting, Unix timestamp decomposition and [`TryMutex`] for a value
//! that one caller at a time can use.

#![no_std]
#![warn(missing_docs, unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

mod any;
/// Futures whose code exists one time in an image.
pub mod future;
/// Checks for JSON input limits.
pub mod json;
mod plain_data;
/// Helpers for byte slices.
pub mod slice;
mod time;
mod try_mutex;
/// Unit prefixes and display of values with units.
pub mod unit;

pub use any::AnyByLayout;
pub use plain_data::PlainData;
pub use time::{
    civil_from_days, days_from_civil, days_in_month, decompose_unix_timestamp, is_leap_year,
};
pub use try_mutex::{TryMutex, TryMutexGuard};
