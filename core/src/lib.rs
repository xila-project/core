//! Xila Core façade crate.
//!
//! This crate re-exports the core subsystems, libraries, and drivers that form
//! the Xila host runtime:
//!
//! - **Subsystems**: [`task`], [`lifecycle`], [`virtual_file_system`], [`users`],
//!   [`time`], [`log`], [`memory`], and (with the `network` and `graphics` features)
//!   [`network`] and [`graphics`]. The `mqtt` feature adds the MQTT client device
//!   to [`network`], and `tcp_client_device` adds the TCP client device.
//! - **System libraries & storage**: [`authentication`], [`executable`],
//!   [`file_system`], [`little_fs`], [`memory_file_system`], [`internationalization`],
//!   [`http`], and [`shared`].
//! - **Optional capabilities**: [`audio`] (`audio`), [`neural_network`] and
//!   [`drivers_neural_network`] (`neural_network`), [`bootsplash`] (`bootsplash`), and
//!   [`time_zone`] and [`local_time`] (`time_zone`; the IANA zone name tables are
//!   features of `xila-time-zone` itself, such as `iana-europe` or `iana-all`),
//!   and `services` (`services`; `services_log` sends their messages to the log).

#![no_std]

pub mod about;

#[cfg(feature = "audio")]
pub use audio;

#[cfg(feature = "neural_network")]
pub use drivers_neural_network;
#[cfg(feature = "neural_network")]
pub use neural_network;

pub use authentication;
#[cfg(feature = "bluetooth")]
pub use bluetooth;
#[cfg(feature = "code_store")]
pub use code_store;
#[cfg(feature = "crash")]
pub use crash;
pub use embedded_i18n as internationalization;
pub use executable;
pub use file_system;
pub use io_error;
pub use lifecycle;
pub use little_fs;
pub use log;
pub use memory;
pub use memory_file_system;
#[cfg(feature = "native_stored_image")]
pub use native_loader;
/// Whether installed programs start from records of the code store. The package installer
/// must then keep the images that the records name.
pub const STARTS_STORED_PROGRAMS: bool = cfg!(feature = "native-stored-executables");
#[cfg(feature = "network")]
pub use network;
pub use shared;
pub use task;
pub use time;
pub use users;
pub use virtual_file_system;
pub use xila_http as http;

#[cfg(feature = "bootsplash")]
pub use bootsplash;

/// Time zone and daylight saving conversion with POSIX TZ rule strings
/// (`xila-time-zone`). With the region features of `xila-time-zone`, such as
/// `iana-europe` or `iana-all`, the `time_zone::iana` module maps IANA zone
/// names to their POSIX TZ strings.
#[cfg(feature = "time_zone")]
pub use time_zone;

/// The system time zone setting (`xila-local-time`): its storage in
/// `/configuration/system/time_zone.json`, its loading at start-up and its
/// publication to every task as the POSIX `TZ` environment variable.
#[cfg(feature = "time_zone")]
pub use local_time;

/// Packaged services (`xila-services`): programs that start at boot from
/// `/system/services` and restart by policy.
#[cfg(feature = "services")]
pub use services;

/// The Core drivers (`xila-drivers-core`). The board mounts `/devices/log` with
/// `drivers_core::log::mount`; the services write their messages to it.
#[cfg(feature = "services_log")]
pub use drivers_core;

#[cfg(feature = "graphics")]
pub use graphics;
