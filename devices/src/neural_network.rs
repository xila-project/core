//! Neural network device class control commands and protocol definitions.
//!
//! Neural network devices are registered under class prefix [`crate::kind::NEURAL_NETWORK`] (`b'N'`).
//!
//! # Protocol Overview
//!
//! Applications interact with neural network character devices using standard VFS
//! operations ([`file_system::BaseOperations`]):
//!
//! - **Fixed-model devices** (`NeuralNetworkDevice`):
//!   A platform mounts a fixed model at a designated path (e.g. `/devices/neural_network/digit_classifier`).
//!   1. Query tensor counts and shapes using [`GET_INPUT_COUNT`], [`GET_INPUT_INFO`],
//!      [`GET_OUTPUT_COUNT`], and [`GET_OUTPUT_INFO`].
//!   2. Select the input tensor index using [`SET_INPUT_INDEX`]. Seek the file descriptor to 0
//!      and write the tensor bytes sequentially with `write()`.
//!   3. Execute inference by issuing the [`COMPUTE`] command.
//!   4. Select the output tensor index using [`SET_OUTPUT_INDEX`]. Seek the file descriptor to 0
//!      and read the result bytes with `read()`.
//!   5. Closing the file descriptor releases the per-open execution arena.
//!
//! - **Runtime model loader devices** (`LoaderDevice`):
//!   A platform mounts a loader node (e.g. `/devices/neural_network/cpu`).
//!   1. Open the loader node. The descriptor starts in the *Staging* state.
//!   2. Write the model binary bytes sequentially from offset 0 using `write()`.
//!      Writes beyond the loader's maximum model size are rejected with [`io_error::Kind::FileTooLarge`].
//!      Non-contiguous writes are rejected with [`io_error::Kind::InvalidArgument`].
//!   3. Send the [`LOAD`] command with a [`LoadRequest`] payload (e.g. TensorFlow Lite format).
//!      Upon successful preparation, the descriptor transitions to the *Ready* state.
//!      With [`LoadRequest::STATES_BY_NAME`], each input that has the name of exactly one output
//!      becomes a state: its contents persist from one [`COMPUTE`] to the next, the model updates
//!      it, and the application does not need to write it before a [`COMPUTE`]. This holds the
//!      key and value caches of a language model in the device. The backend initializes each
//!      state, for example to zero, when it creates the execution of a new descriptor. A
//!      [`COMPUTE`] that fails can leave a state partly updated. No command resets a state.
//!      After such an error, close the descriptor and open it again. The new descriptor starts
//!      with initial states. A loader descriptor then needs the model written and [`LOAD`] sent
//!      again.
//!   4. From this point forward, the descriptor behaves identically to a fixed-model device:
//!      input/output inspection, tensor staging via `write()`, [`COMPUTE`], and output retrieval
//!      via `read()`.
//!   5. Attempting inference commands before [`LOAD`] returns [`io_error::Kind::InvalidState`].
//!      A second [`LOAD`] on a ready descriptor returns [`io_error::Kind::InvalidState`].
//!   6. Closing the descriptor frees both the dynamically allocated model and its execution state.

use file_system::define_command;

define_command!(
    GET_INPUT_COUNT,
    Read,
    crate::kind::NEURAL_NETWORK,
    0x01,
    (),
    u32
);
define_command!(
    GET_INPUT_INFO,
    Read,
    crate::kind::NEURAL_NETWORK,
    0x02,
    u32,
    TensorInfo
);
define_command!(
    SET_INPUT_INDEX,
    Write,
    crate::kind::NEURAL_NETWORK,
    0x03,
    u32,
    ()
);
define_command!(
    GET_OUTPUT_COUNT,
    Read,
    crate::kind::NEURAL_NETWORK,
    0x04,
    (),
    u32
);
define_command!(
    GET_OUTPUT_INFO,
    Read,
    crate::kind::NEURAL_NETWORK,
    0x05,
    u32,
    TensorInfo
);
define_command!(
    SET_OUTPUT_INDEX,
    Write,
    crate::kind::NEURAL_NETWORK,
    0x06,
    u32,
    ()
);
define_command!(COMPUTE, Write, crate::kind::NEURAL_NETWORK, 0x07, (), ());
define_command!(
    GET_INPUT_QUANTIZATION,
    Read,
    crate::kind::NEURAL_NETWORK,
    0x08,
    QuantizationRequest,
    QuantizationEntry
);
define_command!(
    GET_OUTPUT_QUANTIZATION,
    Read,
    crate::kind::NEURAL_NETWORK,
    0x09,
    QuantizationRequest,
    QuantizationEntry
);
define_command!(
    LOAD,
    Write,
    crate::kind::NEURAL_NETWORK,
    0x0A,
    LoadRequest,
    ()
);

/// Maximum rank in the version-one VFS tensor metadata layout.
pub const MAX_TENSOR_RANK: usize = 6;

shared::plain_data! {
    #[repr(C)]
    /// Metadata returned by `GET_INPUT_INFO` and `GET_OUTPUT_INFO`.
    ///
    /// `data_type` uses the TensorFlow Lite tensor type value. `dimensions` contains
    /// the first `rank` dimensions; `rank` cannot exceed `MAX_TENSOR_RANK`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct TensorInfo {
        pub data_type: u32,
        pub rank: u32,
        pub dimensions: [i32; MAX_TENSOR_RANK],
        pub byte_len: u32,
        /// `-1` when the tensor is not quantized.
        pub quantization_axis: i32,
        /// Number of quantization entries, zero when not quantized.
        pub quantization_count: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Selects a quantization entry for an input or output tensor.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct QuantizationRequest {
        pub tensor_index: u32,
        pub quantization_index: u32,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// One scale/zero-point pair for a tensor quantization axis. Layout:
    /// `scale` at offset 0, `reserved` at offset 4 (must be zero when read
    /// back), `zero_point` at offset 8; 16 bytes, no padding.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct QuantizationEntry {
        pub scale: f32,
        pub reserved: u32,
        pub zero_point: i64,
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Request payload for the [`LOAD`] control command.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct LoadRequest {
        /// Protocol version, must be [`LoadRequest::VERSION`] (`1`).
        pub version: u32,
        /// Model format encoding (`0` for TensorFlow Lite).
        pub encoding: u32,
        /// Load options: a combination of [`LoadRequest::STATES_BY_NAME`]. Other bits must be zero.
        pub flags: u32,
        /// Reserved for future expansion; must be zero.
        pub reserved: u32,
    }
}

impl LoadRequest {
    /// Current protocol version.
    pub const VERSION: u32 = 1;
    /// TensorFlow Lite flatbuffer encoding identifier.
    pub const ENCODING_TENSORFLOW_LITE: u32 = 0;
    /// Flag: hold each input and the output of the same name in one state that persists between
    /// inferences of the same descriptor. Inputs and outputs whose name is shared by several
    /// inputs or several outputs are not paired. A loader that cannot hold states fails the load
    /// with [`io_error::Kind::Unsupported`].
    pub const STATES_BY_NAME: u32 = 1 << 0;
    /// Every flag that this protocol version defines.
    pub const KNOWN_FLAGS: u32 = Self::STATES_BY_NAME;

    /// Create a new version-1 load request with the specified model encoding.
    pub const fn new(encoding: u32) -> Self {
        Self {
            version: Self::VERSION,
            encoding,
            flags: 0,
            reserved: 0,
        }
    }

    /// Return this request with `flags` added.
    pub const fn with_flags(mut self, flags: u32) -> Self {
        self.flags |= flags;
        self
    }

    /// Create a new version-1 TensorFlow Lite load request.
    pub const fn tensorflow_lite() -> Self {
        Self::new(Self::ENCODING_TENSORFLOW_LITE)
    }
}

impl Default for LoadRequest {
    fn default() -> Self {
        Self::tensorflow_lite()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantization_entry_is_padding_free() {
        assert_eq!(
            core::mem::size_of::<QuantizationEntry>(),
            core::mem::size_of::<f32>() + core::mem::size_of::<u32>() + core::mem::size_of::<i64>()
        );
        assert_eq!(core::mem::size_of::<QuantizationEntry>(), 16);
        // Only 32-bit x86, which no board uses, aligns a 64-bit integer to 4 bytes.
        let alignment = if cfg!(target_arch = "x86") { 4 } else { 8 };
        assert_eq!(core::mem::align_of::<QuantizationEntry>(), alignment);
    }
}
