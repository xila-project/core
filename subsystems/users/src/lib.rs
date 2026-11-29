//! Users and groups.
//!
//! [`Manager`] keeps users, groups, primary groups, memberships and recorded home
//! directories in RAM. [`UserIdentifier`] and [`GroupIdentifier`] are 16-bit identifiers.
//! The identifier 0 is the root user and the root group.
//! The crate does not store passwords and does not save the data.

#![no_std]
#![warn(missing_docs, unreachable_pub, clippy::wildcard_imports)]

extern crate alloc;

embedded_i18n::i18n!("locales");

mod error;
mod home;
mod identifiers;
mod manager;
pub mod names;

pub use error::{Error, Result};
pub use home::{ROOT_HOME, is_valid_user_home};
pub use identifiers::{GroupIdentifier, GroupIdentifierInner, UserIdentifier, UserIdentifierInner};
pub use manager::Manager;
