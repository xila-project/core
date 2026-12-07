mod binding;
mod data;
#[cfg(feature = "input_injection")]
mod injection;

#[allow(clippy::module_inception)]
mod input;

mod key;
mod state;
mod r#type;
#[cfg(feature = "pointer_wheel")]
mod wheel;

pub use data::InputData;
#[cfg(feature = "input_injection")]
pub(crate) use injection::InputQueue;
pub use input::Input;
pub use key::Key;
pub use state::State;
pub use r#type::InputKind;
