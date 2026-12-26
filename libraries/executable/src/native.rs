use abi_application::{HomeGrant, ProcessLaunch};
use alloc::{boxed::Box, vec::Vec};
use native_loader::{ExecutableMemory, LoadedImage, Process, Startup};
use stackful::{MIN_STACK_SIZE, Stack};
use task::{JoinHandle, TaskIdentifier};

use crate::{Error, ExecutableFormat, FormatHandler, FormatLaunch, FormatRequest, Result};

/// Developer-only handler for raw ELF files on a trusted filesystem.
pub struct NativeFormat {
    memory: &'static dyn ExecutableMemory,
    stack_size: usize,
    file_limit: usize,
    image_limit: usize,
    #[cfg(feature = "shared_libraries")]
    libraries: Option<&'static native_loader::LibraryStore>,
}

impl NativeFormat {
    /// Configure executable memory and budgets for unrelocated file bytes,
    /// installed image bytes and usable coroutine stack bytes.
    ///
    /// # Safety
    /// Every ELF reachable through this handler must be trusted to run in
    /// firmware, implement the current startup ABI, and fit on the chosen
    /// stack. The platform must satisfy the executor and single-core
    /// restrictions of `LoadedImage::start`. Files must be protected against
    /// untrusted modification for the entire load.
    pub const unsafe fn new(
        memory: &'static dyn ExecutableMemory,
        stack_size: usize,
        file_limit: usize,
        image_limit: usize,
    ) -> Self {
        Self {
            memory,
            stack_size,
            file_limit,
            image_limit,
            #[cfg(feature = "shared_libraries")]
            libraries: None,
        }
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
            let stack = prepare(&request, self.stack_size)?;
            let image = self.load(&mut request).await?;
            // SAFETY: `new` requires a trusted image that fits on this stack. `start`
            // keeps the program on the executor of the caller.
            let process = |stack, startup| unsafe { image.process(stack, startup) };
            start(request, stack, process)?.await
        })
    }
}

/// Check a request and allocate the stack of the program.
///
/// The stack comes before the image: a lack of memory must not leave an installed image
/// to unwind.
pub(crate) fn prepare(request: &FormatRequest, stack_size: usize) -> Result<Stack> {
    if stack_size < MIN_STACK_SIZE {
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
    Stack::try_with_min_size(stack_size, MIN_STACK_SIZE)
        .ok_or(Error::Native(native_loader::Error::AllocationFailed))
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
