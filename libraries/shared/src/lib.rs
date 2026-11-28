#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

mod any;
mod plain_data;
// Only `#[macro_export]` macros, which Rust places at the crate root.
mod shadow_type;
pub mod slice;
// Only `#[macro_export]` macros, which Rust places at the crate root.
mod task;
mod time;
pub mod unit;
pub mod utf8;

pub use any::AnyByLayout;
pub use plain_data::PlainData;
pub use time::decompose_unix_timestamp;
