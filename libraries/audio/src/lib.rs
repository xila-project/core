#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

//! PCM playback and a fixed-capacity mixer.
//! See [`device::audio`](::device::audio) for character-device commands.
//!
//! Backends own their hardware stream and a [`Renderer`]; callers own the
//! [`PlaybackBuffer`] or [`AudioSystem`] storage. Codecs and resampling belong to applications.

extern crate alloc;

mod configuration;
mod device;
mod playback;
mod system;

pub use self::device::AudioStreamDevice;
pub use playback::{FailureReporter, OutputDevice, PlaybackBuffer, Renderer};
pub use system::{AudioSystem, OutputHandle, OutputReservation, StreamHandle};
