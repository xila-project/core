use ::file_system::{FileSystemOperations, StateFlags};
use file_system::{Context, Entry, Flags, Path, Size};
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;

use crate::{ItemStatic, SynchronousDirectory, VirtualFileSystem, suspend_on};
use io_error::Result;

pub struct Directory<'a>(SynchronousDirectory<'a>);

impl<'a> Directory<'a> {
    /// Wrap an existing directory for asynchronous reads, preserving its cursor and flags.
    pub const fn from_synchronous_directory(directory: SynchronousDirectory<'a>) -> Self {
        Self(directory)
    }

    pub fn as_synchronous_directory_mut(&mut self) -> &mut SynchronousDirectory<'a> {
        &mut self.0
    }

    pub(crate) fn new(
        virtual_file_system: &'a VirtualFileSystem,
        directory: &'static dyn FileSystemOperations,
        flags: Flags,
        context: Context,
        mount: u8,
    ) -> Self {
        let flags = Flags::new(
            flags.get_access(),
            Some(flags.get_create()),
            Some(flags.get_state().union(StateFlags::NonBlocking)),
        );

        Self(SynchronousDirectory::new(
            virtual_file_system,
            directory,
            flags,
            context,
            mount,
        ))
    }

    pub async fn create(
        virtual_file_system: &'a VirtualFileSystem,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
    ) -> Result<()> {
        virtual_file_system
            .create_directory(task, &path.as_ref())
            .await
    }

    pub async fn open(
        virtual_file_system: &'a VirtualFileSystem,
        task: TaskIdentifier,
        path: impl AsRef<Path>,
    ) -> Result<Self> {
        virtual_file_system
            .open_directory(task, &path.as_ref())
            .await
    }

    /// Read the next entry. A long listing must not keep the executor, so
    /// the read can yield first (see decision 0360).
    pub fn read(&mut self) -> impl core::future::Future<Output = Result<Option<Entry>>> + '_ {
        let mut pending = self.0.virtual_file_system().yield_budget().charge_due(1);
        core::future::poll_fn(move |context| {
            let budget = self.0.virtual_file_system().yield_budget();
            if crate::cooperative::consume_yield(&mut pending, budget, context) {
                return core::task::Poll::Pending;
            }
            core::task::Poll::Ready(self.0.read())
        })
    }

    pub async fn get_position(&mut self) -> Result<Size> {
        self.0.get_position()
    }

    pub async fn set_position(&mut self, position: Size) -> Result<()> {
        self.0.set_position(position)
    }

    pub async fn rewind(&mut self) -> Result<()> {
        self.0.set_position(0)
    }

    #[inline(never)]
    pub fn close(
        self,
        virtual_file_system: &VirtualFileSystem,
    ) -> SingleCopy<impl Future<Output = Result<()>>> {
        single_copy(self.close_body(virtual_file_system))
    }

    async fn close_body(mut self, virtual_file_system: &VirtualFileSystem) -> Result<()> {
        let result = virtual_file_system
            .close_retaining(
                &ItemStatic::Directory(self.0.directory),
                None,
                &mut self.0.context,
            )
            .await;
        self.0.closed = true;
        result
    }

    pub(crate) fn into_blocking_directory(mut self) -> SynchronousDirectory<'a> {
        self.0.flags = self.0.flags.set_status(StateFlags::empty());
        self.0
    }

    pub fn into_synchronous_directory(self) -> SynchronousDirectory<'a> {
        self.0
    }
}

impl Iterator for Directory<'_> {
    type Item = Entry;

    fn next(&mut self) -> Option<Self::Item> {
        suspend_on(self.read()).unwrap()
    }
}
