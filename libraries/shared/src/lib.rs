#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

mod any;
#[cfg(test)]
mod bijective_map;
mod plain_data;
pub mod shadow_type;
pub mod slice;
pub mod task;
mod time;
pub mod unit;
pub mod utf8;

pub use any::AnyByLayout;
pub use plain_data::PlainData;
pub use time::decompose_unix_timestamp;
