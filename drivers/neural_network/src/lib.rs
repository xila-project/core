#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]
extern crate alloc;
mod command;
mod device;
pub use self::device::{LoaderDevice, NeuralNetworkDevice};
