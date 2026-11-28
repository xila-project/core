#![no_std]
#![warn(unreachable_pub, clippy::wildcard_imports)]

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
