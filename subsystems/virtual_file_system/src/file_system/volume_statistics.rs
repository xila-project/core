use core::future::{Future, poll_fn};
use core::task::Poll;

use super::utilities::LookupRoot;
use super::{DirectoryCapability, VirtualFileSystem};
use crate::cooperative::YIELD_UNITS;
use crate::{File, ItemStatic};
use file_system::{Path, VolumeStatistics};
use io_error::Result;
use task::TaskIdentifier;

impl VirtualFileSystem {
    /// Read the size and the free space of the volume that holds `path`.
    ///
    /// The task needs the same permissions as for
    /// [`Self::get_statistics_for_task`]: it must be able to search each
    /// directory of the path. It does not need a permission on the entry.
    ///
    /// The result is an estimate, see [`VolumeStatistics`]. No copy is kept:
    /// each call asks the file system. LittleFS then reads all its metadata, so
    /// do not call this in a loop. The call yields to the executor before it
    /// starts, but not while the file system counts.
    ///
    /// # Errors
    ///
    /// Returns [`io_error::Kind::Unsupported`] if the volume has no fixed size
    /// or the file system cannot report it. The memory file system, which also
    /// holds the device nodes, is such a volume.
    pub fn get_volume_statistics<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &'a impl AsRef<Path>,
    ) -> impl Future<Output = Result<VolumeStatistics>> + 'a {
        self.get_volume_statistics_with_root(task, path.as_ref(), None)
    }

    /// Read the size and the free space of the volume that holds `path`, which
    /// is relative to `root` and cannot leave it. A host uses this for a guest.
    ///
    /// See [`Self::get_volume_statistics`].
    pub fn get_volume_statistics_beneath<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &'a impl AsRef<Path>,
        root: &'a Path,
    ) -> impl Future<Output = Result<VolumeStatistics>> + 'a {
        self.get_volume_statistics_with_root(task, path.as_ref(), Some(LookupRoot::Path(root)))
    }

    async fn get_volume_statistics_with_root(
        &self,
        task: TaskIdentifier,
        path: &Path,
        root: Option<LookupRoot<'_>>,
    ) -> Result<VolumeStatistics> {
        let file_systems = self
            .yield_budget
            .yield_then(YIELD_UNITS, self.file_systems.read())
            .await;
        let user = self.task_manager.get_user(task)?;
        let resolved =
            self.resolve_path_with_root(&file_systems, path, true, false, user, task, root)?;
        file_systems[resolved.mount_index]
            .file_system
            .get_volume_statistics()
    }
}

impl DirectoryCapability<'_> {
    /// Read the size and the free space of the volume that holds `path`, which
    /// is relative to this directory. An empty path names the directory.
    ///
    /// See [`VirtualFileSystem::get_volume_statistics`].
    pub fn get_volume_statistics<'a>(
        &'a self,
        task: TaskIdentifier,
        path: &'a Path,
    ) -> impl Future<Output = Result<VolumeStatistics>> + 'a {
        self.virtual_file_system.get_volume_statistics_with_root(
            task,
            path,
            Some(LookupRoot::Pinned(self)),
        )
    }
}

impl File<'_> {
    /// Read the size and the free space of the volume that holds this file.
    /// Each open file can be asked, also one that is open for writing only.
    ///
    /// See [`VirtualFileSystem::get_volume_statistics`].
    ///
    /// # Errors
    ///
    /// Returns [`io_error::Kind::Unsupported`] for a device or a pipe.
    pub async fn get_volume_statistics(&mut self) -> Result<VolumeStatistics> {
        let file = self.as_synchronous_file_mut();
        let ItemStatic::File(file_system) = file.item else {
            return Err(io_error::Kind::Unsupported);
        };
        let mut pending = file.charge_storage_units(YIELD_UNITS);
        poll_fn(|context| {
            if file.consume_yield(&mut pending, context) {
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
        file_system.get_volume_statistics()
    }
}
