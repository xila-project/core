//! Small types and helpers that other Xila crates share.
//!
//! The crate provides [`PlainData`] and [`AnyByLayout`] for raw payloads, helpers for
//! byte slices and UTF-8 text, unit formatting, Unix timestamp decomposition and
//! macros for polling and for opaque pointer types.

#![no_std]
#![warn(missing_docs, unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

mod any;
/// Futures whose code exists one time in an image.
pub mod future;
/// Checks for JSON input limits.
pub mod json;
mod plain_data;
// Only `#[macro_export]` macros, which Rust places at the crate root.
mod shadow_type;
/// Helpers for byte slices.
pub mod slice;
// Only `#[macro_export]` macros, which Rust places at the crate root.
mod task;
mod time;
/// Unit prefixes and display of values with units.
pub mod unit;
/// Helpers for UTF-8 text.
pub mod utf8;

pub use any::AnyByLayout;
pub use plain_data::PlainData;
pub use time::decompose_unix_timestamp;
