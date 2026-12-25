//! Dynamic model loader interface.
use crate::{Backend, ModelBuffer, ModelEncoding};
use device::neural_network::LoadRequest;
use io_error::{Kind, Result};

/// Options of a [`Loader::load`], decoded from the flags of a [`LoadRequest`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LoadOptions {
    /// Hold each input and the output of the same name in one state that persists between the
    /// inferences of one execution ([`LoadRequest::STATES_BY_NAME`]).
    pub states_by_name: bool,
}

impl LoadOptions {
    /// Decode the flags of a [`LoadRequest`]. Unknown flags return [`Kind::InvalidArgument`].
    pub const fn from_flags(flags: u32) -> Result<Self> {
        if flags & !LoadRequest::KNOWN_FLAGS != 0 {
            return Err(Kind::InvalidArgument);
        }
        Ok(Self {
            states_by_name: flags & LoadRequest::STATES_BY_NAME != 0,
        })
    }
}

/// Lower-half interface for backends capable of dynamic model loading at runtime.
///
/// An implementation of `Loader` is mounted as a VFS device (e.g. `/devices/neural_network/cpu`).
/// Guest applications open the node, write the model bytes sequentially, and send
/// the `LOAD` control command to instantiate a [`Backend`].
pub trait Loader: Send + Sync + 'static {
    /// The concrete backend produced by this loader.
    type Backend: Backend;

    /// Parse, verify, and instantiate an inference backend from an owned aligned model buffer.
    ///
    /// A loader that does not support an option of `options` returns [`Kind::Unsupported`].
    fn load(
        &self,
        encoding: ModelEncoding,
        options: LoadOptions,
        model: ModelBuffer,
    ) -> Result<Self::Backend>;

    /// Maximum model size in bytes accepted by this loader.
    ///
    /// Writes beyond this bound return [`io_error::Kind::FileTooLarge`].
    fn maximum_model_size(&self) -> usize;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_decode_known_flags_only() {
        assert_eq!(LoadOptions::from_flags(0), Ok(LoadOptions::default()));
        assert_eq!(
            LoadOptions::from_flags(LoadRequest::STATES_BY_NAME),
            Ok(LoadOptions {
                states_by_name: true
            })
        );
        assert_eq!(LoadOptions::from_flags(1 << 1), Err(Kind::InvalidArgument));
    }
}
