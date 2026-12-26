//! Start the programs that the package installer put in the code store. See decision 0427.
use alloc::boxed::Box;
use code_store::Store;
use native_loader::{Error as Loader, StoredImage, StoredRecord};

use crate::{
    Error, ExecutableFormat, FormatHandler, FormatLaunch, FormatRequest, Result,
    native::{self, StackSizes},
};

/// Handler of the records of installed programs. The code runs from the store, so a
/// start copies nothing to RAM.
pub struct StoredNativeFormat {
    store: Option<&'static Store<'static>>,
    stack: StackSizes,
}

// SAFETY: `new` requires that all launches run on the thread that uses the store.
unsafe impl Sync for StoredNativeFormat {}

impl StoredNativeFormat {
    /// `store` is `None` if it did not open: each launch then reports this error.
    ///
    /// `stack_size` is the stack of a program that declares no size, and the largest one
    /// that a program can declare. [`Self::with_maximum_stack_size`] permits more.
    ///
    /// # Safety
    /// Only the thread that uses the store may start programs through this handler, or
    /// drop such a launch. Each record that root alone can change must select a trusted
    /// program that fits on the stack that it declares, or on this one. The store
    /// backend and the platform must satisfy `StoredImage::start`.
    pub const unsafe fn new(store: Option<&'static Store<'static>>, stack_size: usize) -> Self {
        Self {
            store,
            stack: StackSizes::new(stack_size),
        }
    }

    /// Let programs declare a stack of at most this number of usable bytes.
    ///
    /// # Panics
    ///
    /// Panic if this value is smaller than the default size.
    pub const fn with_maximum_stack_size(mut self, maximum: usize) -> Self {
        self.stack = self.stack.with_maximum(maximum);
        self
    }

    pub const fn registration(&'static self) -> ExecutableFormat {
        ExecutableFormat::new(StoredRecord::MAGIC, self)
    }
}

/// Read the record, which is the complete file.
async fn read(request: &mut FormatRequest) -> Result<StoredRecord> {
    let mut bytes = [0; StoredRecord::SIZE];
    let mut count = 0;
    if request.file_size == bytes.len() as file_system::Size {
        while count < bytes.len() {
            match request.file.read(&mut bytes[count..]).await? {
                0 => break,
                read => count += read,
            }
        }
    }
    if count != bytes.len() {
        return Err(Error::StoredProgram(Loader::Truncated));
    }
    StoredRecord::decode(&bytes).map_err(Error::StoredProgram)
}

/// Separate the errors that a new installation corrects from the other ones.
fn classify(error: Loader) -> Error {
    match error {
        Loader::Store(code_store::Error::Missing | code_store::Error::Digest)
        | Loader::StoredPlacement
        | Loader::StoredRelocation => Error::StoredProgram(error),
        _ => Error::Native(error),
    }
}

impl FormatHandler for StoredNativeFormat {
    fn applies_identity(&self) -> bool {
        true
    }

    fn launch(&self, mut request: FormatRequest) -> FormatLaunch<'_> {
        Box::pin(async move {
            let store = self
                .store
                .ok_or(Error::Native(Loader::Store(code_store::Error::Storage)))?;
            let record = read(&mut request).await?;
            native::prepare(&request, &self.stack)?;
            // No checked image stays in RAM, so each start reads the complete image one
            // time. The process then takes its own lease.
            let image =
                StoredImage::open(store, record.generation, record.digest).map_err(classify)?;
            let stack = self.stack.allocate(image.stack_size())?;
            // SAFETY: `new` gives the requirements, and the trust policy of `execute`
            // accepted the record. `start` keeps the program on this executor.
            let process = |stack, startup| unsafe { image.process(stack, startup) };
            native::start(request, stack, process)?.await
        })
    }
}
