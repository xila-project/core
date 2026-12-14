//! Allocation-neutral contract between the VFS adapter and an inference backend.
use device::neural_network::{QuantizationEntry, TensorInfo};
use io_error::Result;

/// An immutable prepared model, with independent mutable execution storage per open.
///
/// Implementations own model lifetimes, arena allocation and error translation. Input and
/// output views must refer directly to execution/model storage; the adapter never stages
/// tensors. Backend selection and model loading belong to the runtime assembly.
pub trait Backend: Send + Sync + 'static {
    type Execution: Send + Sync + 'static;
    type Input<'a>: AsMut<[u8]>
    where
        Self: 'a;
    type Output<'a>: AsRef<[u8]>
    where
        Self: 'a;

    fn create_execution(&self) -> Result<Self::Execution>;
    fn owns_execution(&self, execution: &Self::Execution) -> bool;
    fn input_count(&self) -> usize;
    fn output_count(&self) -> usize;
    fn input_info(&self, index: usize) -> Result<TensorInfo>;
    fn output_info(&self, index: usize) -> Result<TensorInfo>;
    fn input_quantization(&self, tensor: usize, entry: usize) -> Result<QuantizationEntry>;
    fn output_quantization(&self, tensor: usize, entry: usize) -> Result<QuantizationEntry>;
    fn input<'a>(
        &self,
        execution: &'a mut Self::Execution,
        index: usize,
    ) -> Result<Self::Input<'a>>;
    fn output<'a>(&self, execution: &'a Self::Execution, index: usize) -> Result<Self::Output<'a>>;
    fn compute(&self, execution: &mut Self::Execution) -> Result<()>;

    /// `true` if input `index` holds a state: the model updates it during an inference and its
    /// contents persist until the next one, so the adapter does not require it to be written
    /// before each inference. Backends without states keep the default.
    ///
    /// A backend that reports a state must initialize it in each new execution, for example to
    /// zero. A state must never contain data from another execution or from freed memory,
    /// because the first inference of an application can read it before any write.
    fn is_state_input(&self, _index: usize) -> bool {
        false
    }
}
