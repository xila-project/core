use abi_application::{HomeGrant, ProcessLaunch};
use alloc::{boxed::Box, vec::Vec};
use core::num::NonZeroU32;
use native_loader::{ExecutableMemory, LoadedImage, Process, Startup};
use stackful::{MIN_STACK_SIZE, Stack};
use task::{JoinHandle, TaskIdentifier};

use crate::{Error, ExecutableFormat, FormatHandler, FormatLaunch, FormatRequest, Result};

/// Usable stack bytes of the programs of one board. See decision 0454.
#[derive(Clone, Copy)]
pub(crate) struct StackSizes {
    default: usize,
    maximum: usize,
}

impl StackSizes {
    pub(crate) const fn new(default: usize) -> Self {
        Self {
            default,
            maximum: default,
        }
    }

    pub(crate) const fn with_maximum(self, maximum: usize) -> Self {
        assert!(
            maximum >= self.default,
            "the maximum stack is smaller than the default stack"
        );
        Self { maximum, ..self }
    }

    /// Allocate the stack that the program declares, or the default one. A smaller stack
    /// than [`MIN_STACK_SIZE`] does not hold the launch and an interrupt.
    pub(crate) fn allocate(&self, declared: Option<NonZeroU32>) -> Result<Stack> {
        let size = declared.map_or(self.default, |size| size.get() as usize);
        if size > self.maximum {
            return Err(Error::Native(native_loader::Error::StackTooLarge {
                declared: size as u32,
                maximum: self.maximum as u32,
            }));
        }
        Stack::try_with_min_size(size, MIN_STACK_SIZE)
            .ok_or(Error::Native(native_loader::Error::AllocationFailed))
    }
}

/// Developer-only handler for raw ELF files on a trusted filesystem.
pub struct NativeFormat {
    memory: &'static dyn ExecutableMemory,
    stack: StackSizes,
    file_limit: usize,
    image_limit: usize,
    #[cfg(feature = "shared_libraries")]
    libraries: Option<&'static native_loader::LibraryStore>,
}

impl NativeFormat {
    /// Configure executable memory and budgets for unrelocated file bytes,
    /// installed image bytes and usable coroutine stack bytes.
    ///
    /// `stack_size` is the stack of a program that declares no size, and the largest one
    /// that a program can declare. [`Self::with_maximum_stack_size`] permits more.
    ///
    /// # Safety
    /// Every ELF reachable through this handler must be trusted to run in
    /// firmware, implement the current startup ABI, and fit on the stack that
    /// it declares, or on the chosen one. The platform must satisfy the
    /// executor and single-core restrictions of `LoadedImage::start`. Files
    /// must be protected against untrusted modification for the entire load.
    pub const unsafe fn new(
        memory: &'static dyn ExecutableMemory,
        stack_size: usize,
        file_limit: usize,
        image_limit: usize,
    ) -> Self {
        Self {
            memory,
            stack: StackSizes::new(stack_size),
            file_limit,
            image_limit,
            #[cfg(feature = "shared_libraries")]
            libraries: None,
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

    /// Use one immutable package generation and its system libraries.
    #[cfg(feature = "shared_libraries")]
    pub const fn with_libraries(mut self, libraries: &'static native_loader::LibraryStore) -> Self {
        self.libraries = Some(libraries);
        self
    }

    pub const fn registration(&'static self) -> ExecutableFormat {
        ExecutableFormat::new(*native_loader::ELF_MAGIC, self)
    }

    async fn load(&self, request: &mut FormatRequest) -> Result<LoadedImage> {
        let size = usize::try_from(request.file_size)
            .ok()
            .filter(|size| *size <= self.file_limit)
            .ok_or(Error::NativeFileTooLarge)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(size)
            .map_err(|_| Error::Native(native_loader::Error::AllocationFailed))?;
        bytes.resize(size, 0);
        let mut unread = bytes.as_mut_slice();
        while !unread.is_empty() {
            let count = request.file.read(unread).await?;
            if count == 0 {
                return Err(Error::Native(native_loader::Error::Truncated));
            }
            unread = &mut unread[count..];
        }
        if request.file.read(&mut [0]).await? != 0 {
            return Err(Error::NativeFileTooLarge);
        }
        #[cfg(feature = "shared_libraries")]
        if let Some(libraries) = self.libraries {
            return libraries
                .load(&bytes, request.parent, self.image_limit)
                .await
                .map_err(Error::Native);
        }
        LoadedImage::load(&bytes, self.memory, self.image_limit).map_err(Error::Native)
    }
}

impl FormatHandler for NativeFormat {
    fn applies_identity(&self) -> bool {
        true
    }

    fn launch(&self, mut request: FormatRequest) -> FormatLaunch<'_> {
        Box::pin(async move {
            prepare(&request, &self.stack)?;
            let image = self.load(&mut request).await?;
            let stack = self.stack.allocate(image.stack_size())?;
            // SAFETY: `new` requires a trusted image that fits on this stack. `start`
            // keeps the program on the executor of the caller.
            let process = |stack, startup| unsafe { image.process(stack, startup) };
            start(request, stack, process)?.await
        })
    }
}

/// Check a request before its image is loaded.
pub(crate) fn prepare(request: &FormatRequest, stack: &StackSizes) -> Result<()> {
    if stack.default < MIN_STACK_SIZE {
        return Err(Error::InvalidStackSize);
    }
    let context = request.standard.context;
    if let Some(spawner) = request.spawner
        && spawner != context.task_manager.get_spawner(request.parent)?
    {
        // Native coroutines must stay on the caller's executor.
        return Err(task::Error::InvalidSpawnerIdentifier.into());
    }
    abi_application::initialize(context.time_manager);
    abi_application::initialize_random(context.virtual_file_system);
    Ok(())
}

/// Give the request to the process that `process` makes, then spawn its task on the
/// executor of the caller. The image can come from RAM or from the code store.
pub(crate) fn start(
    request: FormatRequest,
    stack: Stack,
    process: impl FnOnce(Stack, Startup) -> core::result::Result<Process, native_loader::Error>,
) -> Result<impl Future<Output = Result<(JoinHandle<isize>, TaskIdentifier)>>> {
    let context = request.standard.context;
    let manager = context.task_manager;
    let (name, parent, launch) = (request.name, request.parent, request.launch);
    let (input, output, error) = request.standard.split();
    let wrap = |file: virtual_file_system::File<'static>| {
        Some(abi_application::File::new(file.into_synchronous_file()))
    };
    let startup = Startup {
        arguments: request.arguments,
        standard_input: wrap(input),
        standard_output: wrap(output),
        standard_error: wrap(error),
        process: Some(ProcessLaunch {
            host: context,
            environment: launch.environment,
            home: launch.pinned_home.or_else(|| {
                launch.home.map(|home| HomeGrant::Path {
                    path: home.path,
                    rights: home.rights,
                })
            }),
            network: u32::from(launch.network.bits()),
        }),
    };
    #[cfg(feature = "metrics")]
    let stack_size = stack.usable_size();
    let process = process(stack, startup).map_err(Error::Native)?;
    let spawner = manager.get_spawner(parent)?;
    let identity = launch.identity;
    #[cfg(feature = "terminal_interrupt")]
    let follow_interrupts = launch.follow_interrupts;
    let run = move |task| async move {
        // The program must not run with an identity it was not given.
        if let Some(identity) = identity
            && manager
                .grant_identity(task, identity.user, identity.group)
                .is_err()
        {
            return -1;
        }
        #[cfg(feature = "terminal_interrupt")]
        if follow_interrupts && manager.follow_parent_interrupts().await.is_err() {
            return -1;
        }
        #[cfg(feature = "metrics")]
        let _runtime_memory = manager
            .report_runtime_memory(task, task::metrics::RuntimeMemory::native_stack(stack_size));
        // Make the large future here: a captured one would be stored three times.
        process.run().await as isize
    };
    Ok(async move { Ok(manager.spawn(parent, &name, Some(spawner), run).await?) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn a_program_gets_the_stack_that_it_declares() {
        let sizes = StackSizes::new(8192).with_maximum(12288);
        let usable = |declared| sizes.allocate(NonZeroU32::new(declared)).unwrap();
        assert_eq!(usable(0).usable_size(), 8192, "default");
        assert_eq!(usable(4096).usable_size(), 4096);
        assert_eq!(usable(12288).usable_size(), 12288);
        assert_eq!(usable(1).usable_size(), MIN_STACK_SIZE);
    }

    #[test]
    fn refuses_a_stack_above_the_maximum() {
        let refused = |sizes: StackSizes| {
            let error = sizes.allocate(NonZeroU32::new(8193)).err().unwrap();
            assert!(error.to_string().contains("8193"), "{error}");
            matches!(
                error,
                Error::Native(native_loader::Error::StackTooLarge {
                    declared: 8193,
                    maximum: 8192,
                })
            )
        };
        assert!(refused(StackSizes::new(8192)));
        assert!(refused(StackSizes::new(4096).with_maximum(8192)));
    }
}
