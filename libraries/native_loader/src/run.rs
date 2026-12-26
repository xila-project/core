extern crate alloc;

use alloc::{string::String, vec::Vec};

use abi_application::{
    AnyProcessOwner, File, NativeEntry, ProcessLaunch, ProcessOwner, XilaLifecycle, drive_owned,
};
use core::ptr::NonNull;
use stackful::Coroutine;

use crate::{Error, LoadedImage};

/// Capabilities and arguments owned by the loaded program's coroutine.
#[derive(Default)]
pub struct Startup {
    pub arguments: Vec<String>,
    pub standard_input: Option<File>,
    pub standard_output: Option<File>,
    pub standard_error: Option<File>,
    /// Makes the program a process: it gets a process capability, its explicit
    /// environment if any and its home directory. Without it the program is
    /// started like a linked one, with none of these, and cannot exit early.
    pub process: Option<ProcessLaunch>,
}

/// A program that is ready to run. A drop releases everything that it owns.
///
/// A task that must do some work first can hold this value of three words. The future of
/// [`Process::run`] is much larger, and a closure that captures it stores it more than
/// one time.
pub struct Process {
    // Drop the coroutine before the image that it runs on.
    coroutine: Coroutine,
    owner: AnyProcessOwner,
}

impl Process {
    /// # Safety
    /// Same as `Coroutine::new`. `owner` holds what `entry` runs on.
    unsafe fn new(
        stack: stackful::Stack,
        entry: impl FnOnce() -> i32 + 'static,
        owner: AnyProcessOwner,
    ) -> Self {
        #[cfg(not(feature = "stack-high-water-mark"))]
        let new_coroutine = Coroutine::new;
        #[cfg(feature = "stack-high-water-mark")]
        let new_coroutine = Coroutine::new_measured;
        // SAFETY: the caller meets the same requirements.
        let coroutine = unsafe { new_coroutine(stack, entry) };
        Self { coroutine, owner }
    }

    /// Run the program on the calling task, which must be on the executor that created
    /// this value.
    pub fn run(self) -> impl Future<Output = i32> + 'static {
        drive_owned(self.coroutine, self.owner)
    }
}

impl Startup {
    /// Build the coroutine entry of a program whose code is at its final address, and the
    /// owner of what it runs on.
    ///
    /// # Safety
    /// The loader checked `entry` and the arrays that `lifecycle` returns, and `mapping`
    /// keeps both valid until its drop. The rest is the same as [`LoadedImage::spawn`].
    unsafe fn prepare<M: 'static>(
        self,
        mapping: M,
        entry: NonNull<u8>,
        lifecycle: impl FnOnce(&M) -> *const XilaLifecycle,
    ) -> Result<(impl FnOnce() -> i32 + 'static, ProcessOwner<M>), Error> {
        // SAFETY: the loader validated the entry point, and the owner keeps the image
        // mapped until the program can no longer run.
        let entry: NativeEntry = unsafe { core::mem::transmute(entry.as_ptr()) };
        let Startup {
            arguments,
            standard_input,
            standard_output,
            standard_error,
            process: launch,
        } = self;
        let owner = ProcessOwner::from_startup(
            mapping,
            arguments,
            standard_input,
            standard_output,
            standard_error,
        )
        .map_err(|_| Error::AllocationFailed)?;
        // SAFETY: the owner keeps the validated arrays and their callback alive
        // until the coroutine and its workers can no longer run.
        let run = unsafe {
            owner
                .state()
                .as_mut()
                .set_lifecycle(lifecycle(owner.keep()));
            owner.entry(entry, launch)
        };
        Ok((run, owner))
    }
}

impl LoadedImage {
    /// # Safety
    /// Same as [`LoadedImage::spawn`].
    unsafe fn prepare(
        self,
        startup: Startup,
    ) -> Result<(impl FnOnce() -> i32 + 'static, ProcessOwner<Self>), Error> {
        let entry = self.entry_address();
        // SAFETY: the image checked its entry and arrays, and owns the memory of both.
        let (run, owner) =
            unsafe { startup.prepare(self, entry, |image| image.lifecycle.interface())? };
        #[cfg(dynamic_loading)]
        if let Some(loading) = &owner.keep().loading {
            // SAFETY: the program does not run yet, and the owner keeps the interface at
            // this address until the program can no longer run.
            unsafe {
                owner
                    .state()
                    .as_mut()
                    .set_loading(core::ptr::from_ref(loading).cast());
            }
        }
        Ok((run, owner))
    }

    /// Prepare to run the ELF entry point on the calling task's executor.
    ///
    /// Allocating the process state can fail with [`Error::AllocationFailed`],
    /// which releases the image, the arguments and the streams. Otherwise the returned
    /// future spawns the task and resolves to its join handle and identifier, like
    /// `stackful::spawn_with_result`.
    ///
    /// The image, the process heap and the host state are released when the task finishes
    /// or is cancelled, or when the future is dropped before it completes. So is
    /// everything the program holds. A program that returns, exits or is cancelled has
    /// its arguments, its startup streams and its graphics objects released, and so are
    /// the files, directories, listings, children and sockets it opened and did not close.
    /// A cancelled program is a task future that is dropped while its coroutine is
    /// suspended: its coroutine stack is freed, with no destructor run on it.
    ///
    /// # Safety
    /// The image must come from a trusted source and implement
    /// `int32_t _xila_start(const XilaStartup *)`. Its entry and callees must
    /// obey the startup lifetime rules, fit on the stack, and return without
    /// unwinding or leaving code or data references in other tasks. The caller
    /// must meet the executor affinity and single-core requirements of
    /// `stackful::spawn`.
    pub unsafe fn spawn<T: 'static>(
        self,
        manager: &'static task::Manager,
        parent: task::TaskIdentifier,
        name: &str,
        stack: stackful::Stack,
        startup: Startup,
        map: impl FnOnce(i32) -> T + 'static,
    ) -> Result<
        impl Future<Output = task::Result<(task::JoinHandle<T>, task::TaskIdentifier)>>,
        Error,
    > {
        let (entry, owner) = unsafe { self.prepare(startup)? };
        Ok(unsafe {
            stackful::spawn_with_driver(
                manager,
                parent,
                name,
                stack,
                entry,
                move |coroutine| drive_owned(coroutine, owner.erase()),
                map,
            )
        })
    }

    /// Run the ELF entry point on the calling task, as a future that resolves to its exit
    /// status, without spawning a task for it.
    ///
    /// Dropping the future before it completes cancels the program, as dropping the task
    /// future of [`LoadedImage::spawn`] does: its coroutine stack is freed, and everything
    /// it held is released. The program runs inside the task that polls the future, which is
    /// how a process learns its identity.
    ///
    /// # Safety
    /// Same as [`LoadedImage::spawn`]; the future must be polled on the executor that
    /// created it.
    pub unsafe fn start(
        self,
        stack: stackful::Stack,
        startup: Startup,
    ) -> Result<impl Future<Output = i32> + 'static, Error> {
        // SAFETY: the caller meets the same requirements.
        unsafe { self.process(stack, startup) }.map(Process::run)
    }

    /// Prepare the program of [`LoadedImage::start`] without its future.
    ///
    /// # Safety
    /// Same as [`LoadedImage::start`].
    pub unsafe fn process(
        self,
        stack: stackful::Stack,
        startup: Startup,
    ) -> Result<Process, Error> {
        // SAFETY: the caller meets the requirements of the entry and of the executor.
        unsafe {
            let (entry, owner) = self.prepare(startup)?;
            Ok(Process::new(stack, entry, owner.erase()))
        }
    }
}

#[cfg(feature = "stored_image")]
impl crate::StoredImage {
    /// Run the program on the calling task, like [`LoadedImage::start`]. The process
    /// takes a lease on the image before this function returns. It releases the lease
    /// last, when the future completes or is dropped. After the retirement of the
    /// generation this function fails with [`Error::Store`].
    ///
    /// # Safety
    /// The native trust policy of the caller must authorize this generation. The store
    /// backend must keep the checked bytes unchanged, executable and visible to
    /// instruction fetch until the last lease is released. The rest is the same as
    /// [`LoadedImage::start`].
    pub unsafe fn start(
        &self,
        stack: stackful::Stack,
        startup: Startup,
    ) -> Result<impl Future<Output = i32> + 'static + use<>, Error> {
        // SAFETY: the caller meets the same requirements.
        unsafe { self.process(stack, startup) }.map(Process::run)
    }

    /// Prepare the program of [`StoredImage::start`](crate::StoredImage::start) without
    /// its future. The process takes the lease before this function returns.
    ///
    /// # Safety
    /// Same as [`StoredImage::start`](crate::StoredImage::start).
    pub unsafe fn process(
        &self,
        stack: stackful::Stack,
        startup: Startup,
    ) -> Result<Process, Error> {
        let program = self.acquire()?;
        let entry = program.entry;
        // SAFETY: `StoredImage::open` checked the entry and the arrays at this address,
        // and the lease in `program` excludes the erasure of both. The caller meets the
        // requirements of the entry and of the executor.
        unsafe {
            let (entry, owner) =
                startup.prepare(program, entry, |program| program.lifecycle.interface())?;
            Ok(Process::new(stack, entry, owner.erase()))
        }
    }
}
