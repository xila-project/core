use core::ptr::null_mut;

use super::{Configuration, Directory, convert_result, littlefs};
use crate::{
    File,
    attributes::{self, InternalAttributes},
    constants,
    file::Saved,
};
use alloc::{boxed::Box, ffi::CString};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use file_system::{
    AccessFlags, AttributeFlags, AttributeOperations, Attributes, BaseOperations, Context,
    CreateFlags, DirectBlockDevice, DirectoryOperations, Entry, FileOperations,
    FileSystemOperations, Flags, Inode, Kind, MountOperations, Path, Position, Size,
    mount::{MountCell, MountGuard},
};
use io_error::Result;
use portable_atomic_util::Arc;

// Duplicate contexts share a stable handle rather than copying native C caches.
type SharedContext<T> = Arc<Mutex<CriticalSectionRawMutex, Box<T>>>;

/// Mount and format options for [`FileSystem`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Size of each read, program, and lookahead cache in bytes.
    ///
    /// Use a positive multiple of 16 that divides the device block size.
    /// The cache size must fit in a 32-bit unsigned integer when converted to bits.
    pub cache_size: usize,
    /// Positive number of erase cycles before LittleFS evicts a metadata block
    /// for wear levelling. Use `None` to disable wear levelling.
    ///
    /// LittleFS recommends values in the range `100` to `1000`. Flash-backed
    /// devices should set this (for example, `Some(500)`), while RAM or
    /// host-file storage can leave it unset.
    pub block_cycles: Option<u16>,
}

impl Options {
    /// Creates options with the specified cache size and wear levelling disabled.
    pub const fn new(cache_size: usize) -> Self {
        Self {
            cache_size,
            block_cycles: None,
        }
    }

    /// Sets the cache size in bytes. See [`Self::cache_size`].
    pub const fn set_cache_size(mut self, cache_size: usize) -> Self {
        self.cache_size = cache_size;
        self
    }

    /// Sets the wear levelling cycle count. See [`Self::block_cycles`].
    pub const fn set_block_cycles(mut self, block_cycles: u16) -> Self {
        self.block_cycles = Some(block_cycles);
        self
    }
}

/// A LittleFS mount backed by a direct block device.
///
/// Operations on the same mount use a mutex to serialize access to LittleFS.
/// A synchronous operation returns [`io_error::Kind::WouldBlock`] if the mount
/// is busy. A close of a file or a directory waits instead. Do not close from a
/// context that preempts a holder of the mount on the same core.
pub struct FileSystem {
    file_system: MountCell<MountedFileSystem>,
}

struct MountedFileSystem {
    native: littlefs::lfs_t,
    recovery_required: bool,
    /// The last inode that was given. Zero before the first one of this mount.
    last_inode: Inode,
}

/// The inode of the root. The inodes of the other entries are above it, so
/// they differ from the small numbers of the device and pipe nodes.
const ROOT_INODE: Inode = 1 << 32;

/// The identifier of the root attribute that holds the end of the reserved
/// inodes, as 8 little-endian bytes.
const INODE_END_IDENTIFIER: u8 = 2;

/// The inodes that one write reserves. A new mount skips the rest.
const INODE_GROUP: Inode = 64;

impl MountedFileSystem {
    /// An inode that no other entry of this volume had.
    ///
    /// The volume holds the end of the reserved inodes. The mount stores a new
    /// end before it gives the first inode of a group.
    fn allocate_inode(&mut self) -> Result<Inode> {
        if self.last_inode.is_multiple_of(INODE_GROUP) {
            let mut start = self.last_inode;
            if start == 0 {
                let mut bytes = [0; size_of::<Inode>()];
                let size = convert_result(unsafe {
                    littlefs::lfs_getattr(
                        &mut self.native,
                        c"/".as_ptr(),
                        INODE_END_IDENTIFIER,
                        bytes.as_mut_ptr().cast(),
                        bytes.len() as u32,
                    )
                });
                start = match size {
                    Ok(size) if size as usize == bytes.len() => Inode::from_le_bytes(bytes),
                    Ok(_) => return Err(io_error::Kind::CorruptData),
                    Err(io_error::Kind::MissingAttribute) => ROOT_INODE,
                    Err(error) => return Err(error),
                };
                // Each stored end is a multiple of the group. Round another value up.
                start = start.saturating_add(INODE_GROUP - 1) & !(INODE_GROUP - 1);
            }
            let bytes = start.saturating_add(INODE_GROUP).to_le_bytes();
            convert_result(unsafe {
                littlefs::lfs_setattr(
                    &mut self.native,
                    c"/".as_ptr(),
                    INODE_END_IDENTIFIER,
                    bytes.as_ptr().cast(),
                    bytes.len() as u32,
                )
            })?;
            self.last_inode = start;
        }
        self.last_inode += 1;
        Ok(self.last_inode)
    }

    /// Whether the state in RAM can differ from the volume. After an error of
    /// the device in a commit, a later operation could return `Ok` for data
    /// that a new mount does not find.
    fn needs_recovery(&self) -> bool {
        self.recovery_required || self.native.commit_failed
    }

    fn recover(&mut self) -> Result<()> {
        if !self.needs_recovery() {
            return Ok(());
        }

        self.mount_again()?;
        self.complete_rename()
    }

    /// Replace the mount with a new one that reads the committed state from the
    /// disk.
    ///
    /// The open handles go to the new mount, so that a program that never
    /// closes a handle does not block the volume (xila-project/core#1629).
    /// The state of the old mount in RAM can be wrong, so no handle keeps its
    /// place in a directory:
    ///
    /// - Each handle gets a null metadata pair, the state that LittleFS gives
    ///   to an open file that was removed. No commit changes such a handle,
    ///   and its synchronization marks no other handle.
    /// - A file without write access continues to read the contents that it
    ///   had. `LFS_F_DUSTY` makes the scan for free blocks keep its blocks,
    ///   as for a file that was removed (xila-project/core#1634).
    /// - A file with write access fails from now on, because its data did
    ///   not reach the volume ([`constants::FILE_LOST`]). The pending flags
    ///   stay, so its close returns an error when it had data, also after a
    ///   second replacement.
    /// - A directory fails from now on (`Directory::check_attached`). It does
    ///   not open again by its path: the path can name another directory
    ///   after a rename, and the handle would list it without a new
    ///   permission check.
    fn mount_again(&mut self) -> Result<()> {
        // Keep the old mount blocked if this fails, so the next operation can
        // try again.
        self.recovery_required = true;
        let mut recovered = littlefs::lfs_t::default();
        unsafe {
            convert_result(littlefs::lfs_mount(&mut recovered, self.native.cfg))?;
            let mut node = self.native.mlist;
            recovered.mlist = node;
            self.native.mlist = null_mut();
            while !node.is_null() {
                // SAFETY: LittleFS owns the list, and the mount lock is held.
                // Only a regular file node has the layout of `lfs_file_t`.
                // No reference to the node exists while the file is in use.
                (*node).m.pair = [u32::MAX; 2];
                if (*node).type_ == constants::TYPE_REGULAR {
                    let file = &mut *node.cast::<littlefs::lfs_file_t>();
                    if file.flags & constants::FILE_ACCESS_MASK != constants::FILE_READ_ONLY {
                        file.flags |= constants::FILE_LOST;
                    } else {
                        file.flags |= constants::FILE_DUSTY;
                    }
                }
                node = (*node).next;
            }
            littlefs::lfs_unmount(&mut self.native);
        }
        self.native = recovered;
        self.recovery_required = false;
        Ok(())
    }

    /// Complete a rename that a power cut interrupted. Call this after a mount,
    /// before a file or a directory is open: the repair changes the entry
    /// numbers that open handles hold (xila-project/core#1613). The handles
    /// that `mount_again` moved hold no entry number.
    ///
    /// When the device refuses the repair, the rename stays pending and the
    /// volume is mounted again. The first change then does the next repair.
    fn complete_rename(&mut self) -> Result<()> {
        if self.native.gdisk.tag & constants::PENDING_RENAME != 0
            && unsafe { littlefs::lfs_fs_mkconsistent(&mut self.native) } < 0
        {
            self.mount_again()?;
        }
        Ok(())
    }

    /// Whether LittleFS started to complete a rename and failed. The disk can
    /// already contain the result. A second repair with the same mount would
    /// then delete another file (xila-project/core#1620).
    fn repair_failed(&self) -> bool {
        self.native.gdisk.tag & !self.native.gstate.tag & constants::PENDING_RENAME != 0
    }
}

impl MountedFileSystem {
    /// Take the result of a creation or a save. `holds` tells if a volume has
    /// the new state.
    ///
    /// After [`Saved::Unknown`], the state in RAM can be ahead of the volume.
    /// Thus a second, plain mount of the device reads the entry (it writes
    /// nothing and needs its own buffers), and this mount is replaced before
    /// the next operation, as after a failed rename.
    fn finish(
        &mut self,
        saved: Saved,
        holds: impl FnOnce(&mut littlefs::lfs_t) -> Result<bool>,
    ) -> Result<()> {
        let error = match saved {
            Saved::Done => return Ok(()),
            Saved::Unchanged(error) => return Err(error),
            Saved::Unknown(error) => error,
        };
        self.recovery_required = true;

        let mut volume = littlefs::lfs_t::default();
        if convert_result(unsafe { littlefs::lfs_mount(&mut volume, self.native.cfg) }).is_err() {
            return Err(io_error::Kind::InvalidState);
        }
        let stored = holds(&mut volume);
        unsafe { littlefs::lfs_unmount(&mut volume) };
        match stored {
            Ok(true) => Ok(()),
            Ok(false) => Err(error),
            Err(_) => Err(io_error::Kind::InvalidState),
        }
    }

    fn save_file(
        &mut self,
        path: &Path,
        attributes: &Attributes,
        contents: &[u8],
        exclusive: bool,
    ) -> Result<()> {
        let mut entry = File::prepare_save(
            &mut self.native,
            path,
            attributes,
            contents.len(),
            exclusive,
        )?;
        // A new entry, or an old one from before the inodes.
        if entry.attributes.inode == 0 {
            entry.attributes.inode = self.allocate_inode()?;
        }
        let saved = File::save(&mut self.native, &entry, contents, exclusive);
        self.finish(saved, |volume| File::holds(volume, &entry, contents))
    }
}

// The caller must pass a mounted file system that owns its configuration.
unsafe fn release_mount(native: &mut littlefs::lfs_t) {
    let configuration = native.cfg.cast_mut().cast::<Configuration>();
    unsafe {
        littlefs::lfs_unmount(native);
        drop(Box::from_raw(configuration));
    }
}

impl Drop for MountedFileSystem {
    fn drop(&mut self) {
        unsafe { release_mount(&mut self.native) };
    }
}

impl FileSystem {
    fn build_configuration(
        device: &'static dyn DirectBlockDevice,
        options: Options,
    ) -> Result<Box<Configuration>> {
        let block_size = device
            .get_block_size()
            .map_err(|_| io_error::Kind::InputOutput)?;
        // LittleFS counts blocks in a 32-bit field. Reject a device with more
        // blocks than it can address instead of truncating the count.
        let block_count = u32::try_from(
            device
                .get_block_count()
                .map_err(|_| io_error::Kind::InputOutput)?,
        )
        .map_err(|_| io_error::Kind::InvalidArgument)?;

        Configuration::new(device, block_size, block_count, options).map(Box::new)
    }

    /// Formats the device, then mounts the resulting file system.
    ///
    /// This replaces any existing file system.
    ///
    /// # Errors
    ///
    /// Returns the first error from [`Self::format`] or [`Self::new`].
    pub fn new_format(device: &'static dyn DirectBlockDevice, options: Options) -> Result<Self> {
        Self::format(device, options)?;

        Self::new(device, options)
    }

    /// Mounts the device or formats it if the first mount fails.
    ///
    /// Any error from the first mount triggers an attempt to seek to byte zero,
    /// format the device and mount it again. Formatting replaces existing data.
    ///
    /// # Errors
    ///
    /// Returns an error if the seek, format or second mount fails.
    pub fn get_or_format(device: &'static dyn DirectBlockDevice, options: Options) -> Result<Self> {
        match Self::new(device, options) {
            Ok(file_system) => Ok(file_system),
            Err(_) => {
                device.set_position(0, &Position::Start(0))?;

                Self::format(device, options)?;

                Self::new(device, options)
            }
        }
    }

    /// Mounts an existing LittleFS file system.
    ///
    /// Writes directory attributes to the root if its attributes are missing.
    /// Completes a rename that a power cut interrupted. If the device refuses
    /// this, for example because it is full or read-only, the mount continues.
    /// Compacts each directory log that grew by more than 1,024 bytes since its
    /// last compaction. The mount can thus write, also when the caller only reads.
    /// If the device refuses this, the log stays long and the mount continues.
    /// Use one mount for each device at a time.
    /// The device block size must be at least 128 bytes.
    ///
    /// # Errors
    ///
    /// Returns [`io_error::Kind::InputOutput`] if the device geometry cannot be
    /// read. Returns [`io_error::Kind::InvalidArgument`] if the configuration
    /// is not valid:
    ///
    /// - the block size is less than 128 bytes or more than `u32::MAX / 2 + 8`;
    /// - the block count is less than 2 or does not fit in a `u32`;
    /// - the cache size is zero, is not a multiple of 16, does not divide the
    ///   block size, or is more than `u32::MAX / 8`;
    /// - `block_cycles` is `Some(0)`.
    ///
    /// Propagates errors from the mount and root attribute operations.
    pub fn new(device: &'static dyn DirectBlockDevice, options: Options) -> Result<Self> {
        let configuration = Box::into_raw(Self::build_configuration(device, options)?);
        let mut native = littlefs::lfs_t::default();
        let result = unsafe { littlefs::lfs_mount(&mut native, configuration.cast()) };
        if let Err(error) = convert_result(result) {
            // LittleFS already released its caches on failure.
            unsafe { drop(Box::from_raw(configuration)) };
            return Err(error);
        }

        if let Err(error) = Self::ensure_root_attributes(&mut native) {
            unsafe { release_mount(&mut native) };
            return Err(error);
        }

        let mut mounted = MountedFileSystem {
            native,
            recovery_required: false,
            last_inode: 0,
        };
        // If this fails, the first operation mounts the volume again.
        let _ = mounted.complete_rename();

        let file_system = Self {
            file_system: MountCell::new(mounted),
        };
        // An error does not stop the mount: the volume keeps the long logs.
        let _ = file_system
            .operation(|native| convert_result(unsafe { littlefs::lfs_fs_compact_logs(native) }));

        Ok(file_system)
    }

    #[inline(never)]
    fn ensure_root_attributes(file_system: &mut littlefs::lfs_t) -> Result<()> {
        unsafe {
            let result = convert_result(littlefs::lfs_getattr(
                file_system,
                c"/".as_ptr(),
                InternalAttributes::IDENTIFIER,
                null_mut(),
                0,
            ));

            if result != Err(io_error::Kind::MissingAttribute) {
                return result.map(drop);
            }

            let mut internal_attributes = InternalAttributes::new();
            internal_attributes.kind = Kind::Directory as u8;
            internal_attributes.inode = ROOT_INODE;
            convert_result(littlefs::lfs_setattr(
                file_system,
                c"/".as_ptr(),
                InternalAttributes::IDENTIFIER,
                &raw const internal_attributes as *const _,
                size_of::<InternalAttributes>() as u32,
            ))
            .map(drop)
        }
    }

    /// Creates an empty LittleFS file system on the device.
    ///
    /// This replaces any existing file system. See [`Self::new`] for the
    /// device geometry requirements.
    ///
    /// # Errors
    ///
    /// Returns the same configuration errors as [`Self::new`]. Propagates
    /// errors from LittleFS formatting.
    pub fn format(device: &'static dyn DirectBlockDevice, options: Options) -> Result<()> {
        let configuration = Self::build_configuration(device, options)?;

        let mut file_system = littlefs::lfs_t::default();

        let result = unsafe { littlefs::lfs_format(&mut file_system, configuration.as_raw()) };
        drop(configuration);
        convert_result(result).map(drop)
    }

    /// Write the current entries of each directory to a new log, without the
    /// commits that they replaced. A later mount or path search then reads
    /// less. The entries, their attributes and the format do not change.
    ///
    /// This erases at least one block for each directory. LittleFS already does it
    /// for one directory when its log is full, so a mounted device does not need
    /// this function. It is for a program that writes an image.
    ///
    /// # Errors
    ///
    /// Returns [`io_error::Kind::WouldBlock`] if the mount is busy, or the
    /// error of the device.
    pub fn compact(&self) -> Result<()> {
        self.operation(|file_system| {
            let configuration = file_system.cfg.cast_mut();
            // SAFETY: the mount owns its configuration, which comes from
            // `Box::into_raw`, and the mount lock is held.
            let result = unsafe {
                // Only `lfs_fs_gc` uses this value. It compacts each log that
                // is longer. A mount accepts 0 or at least half a block.
                (*configuration).compact_thresh = 1;
                let result = littlefs::lfs_fs_gc(file_system);
                (*configuration).compact_thresh = 0;
                result
            };
            convert_result(result).map(drop)
        })
    }

    /// Runs a synchronous closure with exclusive access to the native mount.
    ///
    /// Attempts pending mount recovery before it calls the closure.
    ///
    /// # Errors
    ///
    /// Returns [`io_error::Kind::WouldBlock`] if the mount is busy or
    /// [`io_error::Kind::DeviceUnavailable`] if it has been unmounted.
    /// Propagates errors from recovery or the closure.
    ///
    /// # Panics
    ///
    /// A panic from the closure propagates to the caller.
    pub(crate) fn operation<T>(
        &self,
        operation: impl FnOnce(&mut littlefs::lfs_t) -> Result<T>,
    ) -> Result<T> {
        self.operation_with_mount(|mount| operation(&mut mount.native))
    }

    /// Create or replace the regular file at `path` with `contents` and
    /// `attributes`, so that a power cut leaves the previous entry or the
    /// complete new one. LittleFS writes the data to new blocks, then stores
    /// the name, the structure and the attributes in one commit.
    ///
    /// For a replacement, the fields of `attributes` that the mask selects
    /// replace the stored ones, and the others stay. With `exclusive`, an
    /// existing entry is an error. A file that is open for reading keeps the
    /// previous contents until it closes.
    ///
    /// # Errors
    ///
    /// - [`io_error::Kind::AlreadyExists`]: `exclusive` is set and the path
    ///   has an entry.
    /// - [`io_error::Kind::IsADirectory`], [`io_error::Kind::InvalidArgument`]:
    ///   the entry is not a regular file, or `attributes` gives another kind.
    /// - [`io_error::Kind::ResourceBusy`]: the file is open for writing.
    /// - [`io_error::Kind::FileTooLarge`]: `contents` has more than
    ///   [`crate::MAXIMUM_SAVE_SIZE`] bytes.
    /// - [`io_error::Kind::InvalidState`]: the device failed and the entry
    ///   could not be read back. The volume holds the previous or the new
    ///   state: read the file again before you rely on one of them.
    /// - Each other error, also [`io_error::Kind::NoSpace`] and an error of
    ///   the device: the volume holds the previous state.
    ///
    /// # Errors of the device
    ///
    /// An error before the commit, for example a failed read of the lookup
    /// or of the data blocks, means the previous state. The mount continues.
    ///
    /// An error after the start of the commit does not tell the state. A
    /// second mount of the volume then reads the entry: the result is `Ok`
    /// when the volume holds the new state. The file system mounts the volume
    /// again before the next operation, also after `Ok`. The files and the
    /// directories that are open at that time go to the new mount
    /// (xila-project/core#1629):
    ///
    /// - A file without write access continues to read the contents that it
    ///   had.
    /// - A file with write access returns [`io_error::Kind::InputOutput`] for
    ///   each read, write, position change, flush and attribute change. Its
    ///   close returns that error when the file had data that the volume did
    ///   not get.
    /// - A directory returns [`io_error::Kind::InputOutput`] for each read,
    ///   rewind and position operation. The program must open it again.
    pub fn save_file(
        &self,
        path: &Path,
        attributes: &Attributes,
        contents: &[u8],
        exclusive: bool,
    ) -> Result<()> {
        self.operation_with_mount(|mount| mount.save_file(path, attributes, contents, exclusive))
    }

    /// Create an entry without Xila attributes: a file with `content`, or a
    /// directory when `content` is `None`. Firmware that wrote the attributes
    /// after the entry can leave this state on a disk.
    #[cfg(feature = "test_harness")]
    pub fn create_entry_without_attributes(
        &self,
        path: &Path,
        content: Option<&[u8]>,
    ) -> Result<()> {
        let path = CString::new(path.as_str()).map_err(|_| io_error::Kind::InvalidArgument)?;
        self.operation(|file_system| {
            let Some(content) = content else {
                return convert_result(unsafe { littlefs::lfs_mkdir(file_system, path.as_ptr()) })
                    .map(drop);
            };
            let mut file = littlefs::lfs_file_t::default();
            convert_result(unsafe {
                littlefs::lfs_file_open(
                    file_system,
                    &mut file,
                    path.as_ptr(),
                    constants::OPEN_READ_WRITE | constants::OPEN_CREATE,
                )
            })?;
            let written = convert_result(unsafe {
                littlefs::lfs_file_write(
                    file_system,
                    &mut file,
                    content.as_ptr().cast(),
                    content.len() as u32,
                )
            });
            let closed =
                convert_result(unsafe { littlefs::lfs_file_close(file_system, &mut file) });
            written.and(closed).map(drop)
        })
    }

    /// Lock the mount for a close. Waits while another executor holds it.
    ///
    /// A close must not fail on a busy mount: its caller then frees the handle,
    /// and LittleFS keeps a pointer to each open handle. A close cannot await,
    /// because destructors call it. No holder awaits while it holds the lock,
    /// so the wait ends after one call into LittleFS.
    fn wait_for_mount(&self) -> Result<MountGuard<'_, MountedFileSystem>> {
        loop {
            match self.file_system.try_get() {
                Err(io_error::Kind::WouldBlock) => core::hint::spin_loop(),
                result => return result,
            }
        }
    }

    fn operation_with_mount<T>(
        &self,
        operation: impl FnOnce(&mut MountedFileSystem) -> Result<T>,
    ) -> Result<T> {
        let mount = &mut *self.file_system.try_get()?;
        mount.recover()?;
        let result = operation(mount);
        Self::drop_read_cache_on_error(&mut mount.native, &result);
        // Not for each error: a new mount makes each open file with write
        // access lose its data, and each open directory fail.
        if result.is_err() && mount.repair_failed() {
            mount.recovery_required = true;
        }
        result
    }

    fn drop_read_cache_on_error<T>(file_system: &mut littlefs::lfs_t, result: &Result<T>) {
        // A failed device read can leave stale bytes under the failed block's
        // cache key. Invalidate the cache before another operation uses it.
        if matches!(
            result,
            Err(io_error::Kind::InputOutput | io_error::Kind::CorruptData)
        ) {
            attributes::drop_read_cache(file_system);
        }
    }

    /// Runs a synchronous closure with exclusive access to the mount and handle.
    ///
    /// The context must hold a LittleFS handle of type `I`.
    ///
    /// # Errors
    ///
    /// Returns the errors from [`Self::operation`]. Returns
    /// [`io_error::Kind::InvalidArgument`] if the context lacks the requested
    /// handle type or [`io_error::Kind::WouldBlock`] if the handle is busy.
    ///
    /// # Panics
    ///
    /// A panic from the closure propagates to the caller.
    pub(crate) fn operation_with_context<I: 'static, T>(
        &self,
        context: &mut Context,
        operation: impl FnOnce(&mut littlefs::lfs_t, &mut I) -> Result<T>,
    ) -> Result<T> {
        self.operation(|file_system| {
            let file = context
                .get_private_data_of_type::<SharedContext<I>>()
                .ok_or(io_error::Kind::InvalidArgument)?;
            let mut file = file.try_lock().map_err(|_| io_error::Kind::WouldBlock)?;
            operation(file_system, &mut file)
        })
    }
}

unsafe impl Send for FileSystem {}
unsafe impl Sync for FileSystem {}

impl MountOperations for FileSystem {
    /// Sync the backing device before unmounting if there are no open handles.
    /// A sync error leaves the file system mounted. A forced detach leaves
    /// open handles' unsynchronized data uncommitted.
    fn unmount(&self) -> Result<()> {
        let mount = self.file_system.try_get()?;
        if mount.native.mlist.is_null()
            && unsafe { super::callbacks::flush_callback(mount.native.cfg) } != 0
        {
            return Err(io_error::Kind::InputOutput);
        }
        mount.unmount();
        Ok(())
    }
}

impl FileSystemOperations for FileSystem {
    #[cfg(feature = "storage-format")]
    fn uses_block_device(&self, device: &dyn DirectBlockDevice) -> Result<bool> {
        let mount = self.file_system.try_get()?;
        let configuration = mount.native.cfg;
        let backing = unsafe { Configuration::device(configuration) };
        Ok(core::ptr::addr_eq(backing, device))
    }

    /// Count the used blocks from the metadata. The time depends on the number
    /// of files and directories and not on the size of the files.
    ///
    /// The blocks that an open file replaces count until its next flush.
    #[cfg(feature = "volume_statistics")]
    fn get_volume_statistics(&self) -> Result<file_system::VolumeStatistics> {
        self.operation(|file_system| {
            let used = convert_result(unsafe { littlefs::lfs_fs_size(file_system) })?;
            let block_count = file_system.block_count;
            Ok(file_system::VolumeStatistics {
                // SAFETY: a mounted file system owns its configuration.
                block_size: unsafe { (*file_system.cfg).block_size },
                block_count: block_count.into(),
                // An open file can share blocks with its previous content, so
                // the count can exceed the volume.
                free_block_count: block_count.saturating_sub(used).into(),
            })
        })
    }

    /// Scan for free blocks in steps, if the known free blocks are not
    /// sufficient. The mount is not locked between two steps.
    #[cfg(feature = "stepped_block_scan")]
    fn prepare_write(&self, context: &mut Context, position: Size, length: usize) -> Result<bool> {
        // About 64 reads of a block list, or 8 files of a directory.
        const STEP_WORK: u32 = 64;

        self.operation_with_context(context, |file_system, file: &mut File| {
            // No scan for a write that is refused: it must return its own error.
            file.check_write()?;
            let blocks = file.blocks_for_write(file_system, position, length);
            if blocks == 0 {
                return Ok(false);
            }
            let state = convert_result(unsafe {
                littlefs::lfs_fs_scan_step(file_system, blocks, STEP_WORK)
            })?;
            Ok(state != 0)
        })
    }

    fn supports_confined_namespace(&self) -> bool {
        true
    }

    fn writable_attributes(&self) -> file_system::AttributeFlags {
        InternalAttributes::PERSISTED_ATTRIBUTE_FLAGS
    }

    fn persistent_attributes(&self) -> file_system::AttributeFlags {
        InternalAttributes::PERSISTED_ATTRIBUTE_FLAGS
    }

    fn rename(&self, source: &Path, destination: &Path) -> Result<()> {
        self.operation_with_mount(|mount| {
            let file_system = &mut mount.native;
            let source =
                CString::new(source.as_str()).map_err(|_| io_error::Kind::InvalidArgument)?;

            let destination =
                CString::new(destination.as_str()).map_err(|_| io_error::Kind::InvalidArgument)?;

            if source != destination {
                let mut probe = littlefs::lfs_file_t::default();
                let opened = unsafe {
                    littlefs::lfs_file_open(
                        file_system,
                        &mut probe,
                        source.as_ptr(),
                        constants::OPEN_READ_ONLY,
                    )
                };
                if opened >= 0 {
                    let busy = crate::open_metadata::has_other_open(file_system, &probe);
                    convert_result(unsafe { littlefs::lfs_file_close(file_system, &mut probe) })?;
                    if busy {
                        return Err(io_error::Kind::ResourceBusy);
                    }
                } else if opened != littlefs::lfs_error_LFS_ERR_ISDIR {
                    convert_result(opened)?;
                }
            }

            let result = convert_result(unsafe {
                littlefs::lfs_rename(file_system, source.as_ptr(), destination.as_ptr())
            });
            if matches!(
                result,
                Err(io_error::Kind::InputOutput
                    | io_error::Kind::CorruptData
                    | io_error::Kind::NoSpace)
            ) {
                // A failed commit may already be on disk. Before any further
                // operation, reload the move state. See littlefs-project/littlefs#1229.
                mount.recovery_required = true;
            }
            result.map(|_| ())
        })
    }

    fn remove(&self, path: &Path) -> Result<()> {
        let path = CString::new(path.as_str()).map_err(|_| io_error::Kind::InvalidArgument)?;

        self.operation(|file_system| {
            convert_result(unsafe { littlefs::lfs_remove(file_system, path.as_ptr()) })?;

            Ok(())
        })
    }

    fn create_directory(&self, path: &Path, attributes: &Attributes) -> Result<()> {
        self.operation_with_mount(|mount| {
            // A new inode when the caller gives none. Zero is not an inode.
            let mut attributes = attributes.clone();
            if attributes.get_inode().is_none_or(|&inode| inode == 0) {
                attributes = attributes.set_inode(mount.allocate_inode()?);
            }
            let entry = Directory::prepare_create(path, &attributes)?;
            let created = Directory::create(&mut mount.native, &entry);
            mount.finish(created, |volume| Directory::holds(volume, &entry))
        })
    }

    fn lookup_directory(&self, context: &mut Context, path: &Path) -> Result<()> {
        self.operation(|file_system| {
            let directory = Directory::lookup(file_system, path)?;
            context.set_private_data(Box::new(Arc::new(
                Mutex::<CriticalSectionRawMutex, _>::new(directory),
            )));
            Ok(())
        })
    }

    fn lookup_file(&self, context: &mut Context, path: &Path, flags: Flags) -> Result<()> {
        self.operation_with_mount(|mount| {
            let mut file = File::lookup(&mut mount.native, path, flags)?;
            // An open for writing can create the file, and LittleFS gives it
            // no inode. The close stores this one. The file is open here, so a
            // failure must not return: it leaves the inode 0.
            if flags.get_create().contains(CreateFlags::Create)
                && flags.get_access().contains(AccessFlags::Write)
                && *file.inode_mut() == 0
                && let Ok(inode) = mount.allocate_inode()
            {
                *file.inode_mut() = inode;
            }
            context.set_private_data(Box::new(Arc::new(
                Mutex::<CriticalSectionRawMutex, _>::new(file),
            )));
            Ok(())
        })
    }

    fn create_file(&self, path: &Path, attributes: &Attributes) -> Result<()> {
        self.operation_with_mount(|mount| mount.save_file(path, attributes, &[], true))
    }

    fn get_attributes(&self, path: &Path, attributes: &mut Attributes) -> Result<()> {
        let requested = attributes.get_mask();
        if requested.is_empty() {
            return Ok(());
        }

        self.operation(|file_system| {
            let path = CString::new(path.as_str()).map_err(|_| io_error::Kind::InvalidArgument)?;

            let mut internal_attributes = InternalAttributes::new();

            match internal_attributes.read(file_system, &path) {
                Ok(()) => {
                    internal_attributes.update_attributes(attributes)?;

                    if requested.contains(AttributeFlags::Size)
                        && matches!(internal_attributes.kind()?, Kind::File | Kind::SymbolicLink)
                    {
                        let mut info = littlefs::lfs_info::default();

                        convert_result(unsafe {
                            littlefs::lfs_stat(file_system, path.as_ptr(), &mut info)
                        })?;

                        *attributes = attributes.clone().set_size(info.size as Size);
                    }
                }
                // A power loss during creation can leave an entry without
                // attributes. The name still exists: report the fields
                // `lfs_stat` can provide (kind, size, inode 0) so it can be
                // inspected and removed. Owner, permissions and times stay
                // unavailable: requests for them fail closed with
                // `MissingAttribute` instead of reporting root with no rights.
                Err(io_error::Kind::MissingAttribute) => {
                    const STAT_FIELDS: AttributeFlags = AttributeFlags::Kind
                        .union(AttributeFlags::Inode)
                        .union(AttributeFlags::Size);
                    // Only requests fully answerable from `lfs_stat` fall back;
                    // anything asking for stored metadata (owner, permissions,
                    // times) still fails closed with `MissingAttribute`.
                    if !requested.difference(STAT_FIELDS).is_empty() {
                        return Err(io_error::Kind::MissingAttribute);
                    }
                    let stat_only = requested;
                    let mut info = littlefs::lfs_info::default();
                    convert_result(unsafe {
                        littlefs::lfs_stat(file_system, path.as_ptr(), &mut info)
                    })?;
                    *attributes = attributes.clone().set_mask(stat_only);
                    if stat_only.contains(AttributeFlags::Kind) {
                        let kind = if info.type_ == constants::TYPE_DIRECTORY {
                            Kind::Directory
                        } else {
                            Kind::File
                        };
                        *attributes = attributes.clone().set_kind(kind);
                    }
                    if stat_only.contains(AttributeFlags::Inode) {
                        *attributes = attributes.clone().set_inode(0);
                    }
                    if stat_only.contains(AttributeFlags::Size)
                        && info.type_ == constants::TYPE_REGULAR
                    {
                        *attributes = attributes.clone().set_size(info.size as Size);
                    }
                }
                Err(error) => return Err(error),
            }

            Ok(())
        })
    }

    fn set_attributes(&self, path: &Path, attributes: &Attributes) -> Result<()> {
        let mask = attributes.get_mask();
        if mask.is_empty() {
            return Ok(());
        }
        InternalAttributes::validate_attribute_mask(mask)?;

        self.operation(|file_system| {
            let path = CString::new(path.as_str()).map_err(|_| io_error::Kind::InvalidArgument)?;

            let mut internal_attributes = InternalAttributes::new();

            if mask != InternalAttributes::PERSISTED_ATTRIBUTE_FLAGS {
                internal_attributes.read(file_system, &path)?;
            }

            internal_attributes.update_with_attributes(attributes)?;

            // Pin a native identity through the metadata commit (which may
            // relocate directory blocks). The probe has no configured attrs.
            let mut probe = littlefs::lfs_file_t::default();
            let opened = unsafe {
                littlefs::lfs_file_open(
                    file_system,
                    &mut probe,
                    path.as_ptr(),
                    constants::OPEN_READ_ONLY,
                )
            };
            if opened < 0 && opened != littlefs::lfs_error_LFS_ERR_ISDIR {
                convert_result(opened)?;
            }
            let result = convert_result(unsafe {
                littlefs::lfs_setattr(
                    file_system,
                    path.as_ptr(),
                    InternalAttributes::IDENTIFIER,
                    &internal_attributes as *const _ as *const _,
                    size_of::<InternalAttributes>() as u32,
                )
            });
            if opened >= 0 {
                if result.is_ok() {
                    crate::open_metadata::synchronize(file_system, &probe, &internal_attributes);
                }
                let close =
                    convert_result(unsafe { littlefs::lfs_file_close(file_system, &mut probe) });
                result?;
                close?;
            } else {
                result?;
            }
            Ok(())
        })
    }
}

impl AttributeOperations for FileSystem {
    fn get_attributes(&self, context: &mut Context, attributes: &mut Attributes) -> Result<()> {
        if attributes.get_mask().is_empty() {
            return Ok(());
        }

        if let Some(file) = context.get_private_data_of_type::<SharedContext<File>>() {
            self.operation(|file_system| {
                file.try_lock()
                    .map_err(|_| io_error::Kind::WouldBlock)?
                    .get_attributes(file_system, attributes)
            })
        } else if let Some(directory) =
            context.get_private_data_of_type::<SharedContext<Directory>>()
        {
            let directory = directory
                .try_lock()
                .map_err(|_| io_error::Kind::WouldBlock)?;
            // The LittleFS handle of a directory has no attributes.
            FileSystemOperations::get_attributes(self, directory.path(), attributes)
        } else {
            Err(io_error::Kind::InvalidArgument)
        }
    }

    fn set_attributes(&self, context: &mut Context, attributes: &Attributes) -> Result<()> {
        let mask = attributes.get_mask();
        if mask.is_empty() {
            return Ok(());
        }

        if let Some(file) = context.get_private_data_of_type::<SharedContext<File>>() {
            self.operation(|file_system| {
                file.try_lock()
                    .map_err(|_| io_error::Kind::WouldBlock)?
                    .set_attributes(file_system, attributes)
            })
        } else if let Some(directory) =
            context.get_private_data_of_type::<SharedContext<Directory>>()
        {
            directory
                .try_lock()
                .map_err(|_| io_error::Kind::WouldBlock)?
                .set_attributes(attributes)
        } else {
            Err(io_error::Kind::InvalidArgument)
        }
    }
}

impl BaseOperations for FileSystem {
    fn read(
        &self,
        context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| {
            self.operation_with_context(context, |file_system, file: &mut File| {
                file.read(file_system, buffer, absolute_position)
            })
        })
    }

    fn write(
        &self,
        context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        absolute_position: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| {
            self.operation_with_context(context, |file_system, file: &mut File| {
                file.write(file_system, buffer, absolute_position)
            })
        })
    }

    fn set_position(
        &self,
        context: &mut Context,
        current_position: Size,
        position: &Position,
    ) -> Result<Size> {
        self.operation_with_context(context, |file_system, file: &mut File| {
            file.set_position(file_system, current_position, position)
        })
    }

    fn flush(
        &self,
        context: &mut Context,
        _cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<()>> {
        file_system::ready(|| {
            self.operation_with_context(context, |file_system, file: &mut File| {
                file.flush(file_system)
            })
        })
    }

    fn clone_context(&self, context: &Context) -> Result<Context> {
        if let Some(file) = context.get_private_data_of_type::<SharedContext<File>>() {
            Ok(Context::new(Some(file.clone())))
        } else if let Some(directory) =
            context.get_private_data_of_type::<SharedContext<Directory>>()
        {
            Ok(Context::new(Some(directory.clone())))
        } else {
            Err(io_error::Kind::InvalidArgument)
        }
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        let mount = &mut *self.wait_for_mount()?;
        let file = context
            .get_private_data_of_type::<SharedContext<File>>()
            .ok_or(io_error::Kind::InvalidArgument)?;
        let mut result = Ok(());
        if Arc::strong_count(file) == 1 {
            let mut file = file.try_lock().map_err(|_| io_error::Kind::WouldBlock)?;
            result = if mount.needs_recovery() || file.is_detached() {
                file.close_without_sync(&mut mount.native)
            } else {
                file.close(&mut mount.native)
            };
            Self::drop_read_cache_on_error(&mut mount.native, &result);
        }
        context.take_private_data_of_type::<SharedContext<File>>();
        result
    }
}

impl FileOperations for FileSystem {}

impl DirectoryOperations for FileSystem {
    fn read(&self, context: &mut Context) -> Result<Option<Entry>> {
        self.operation_with_context(context, |file_system, directory: &mut Directory| {
            directory.read(file_system)
        })
    }

    fn get_position(&self, context: &mut file_system::Context) -> Result<Size> {
        self.operation_with_context(context, |file_system, directory: &mut Directory| {
            directory.get_position(file_system)
        })
    }

    fn set_position(&self, context: &mut Context, position: Size) -> Result<()> {
        self.operation_with_context(context, |file_system, directory: &mut Directory| {
            directory.set_position(file_system, position)
        })
    }

    fn rewind(&self, context: &mut Context) -> Result<()> {
        self.operation_with_context(context, |file_system, directory: &mut Directory| {
            directory.rewind(file_system)
        })
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        let mount = &mut *self.wait_for_mount()?;
        let directory = context
            .get_private_data_of_type::<SharedContext<Directory>>()
            .ok_or(io_error::Kind::InvalidArgument)?;
        if Arc::strong_count(directory) == 1 {
            directory
                .try_lock()
                .map_err(|_| io_error::Kind::WouldBlock)?
                .close(&mut mount.native)?;
        }
        context.take_private_data_of_type::<SharedContext<Directory>>();

        Ok(())
    }
}

/// Mounts the first valid Xila partition on an existing disk.
///
/// Checks the master boot record, the disk signature and the partition
/// bounds before mounting. The mount can initialize root attributes.
///
/// # Errors
///
/// Returns [`io_error::Kind::CorruptData`] if the partition table cannot be
/// read or is invalid, the disk signature is wrong, or the Xila partition
/// is missing or cannot be opened. Propagates errors from reading the device
/// block count and mounting the partition.
pub fn mount_disk<D: DirectBlockDevice>(
    device: &'static D,
    options: Options,
) -> Result<FileSystem> {
    use file_system::mbr::{Mbr, PartitionKind, XILA_DISK_SIGNATURE, create_partition_device};
    let mbr = Mbr::read_from_device(device).map_err(|_| io_error::Kind::CorruptData)?;
    let count = device.get_block_count()?;
    for entry in mbr.partitions.iter().filter(|entry| entry.is_valid()) {
        if entry.start_block == 0 || entry.start_block as u64 + entry.block_count as u64 > count {
            return Err(io_error::Kind::CorruptData);
        }
    }
    mbr.validate().map_err(|_| io_error::Kind::CorruptData)?;
    if mbr.get_disk_signature() != XILA_DISK_SIGNATURE {
        return Err(io_error::Kind::CorruptData);
    }
    let entry = mbr
        .partitions
        .iter()
        .find(|entry| entry.is_valid() && entry.kind == PartitionKind::Xila)
        .ok_or(io_error::Kind::CorruptData)?;
    let partition =
        create_partition_device(device, entry).map_err(|_| io_error::Kind::CorruptData)?;
    FileSystem::new(Box::leak(Box::new(partition)), options)
}

#[cfg(test)]
mod tests;

#[cfg(all(test, feature = "volume_statistics"))]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit test counts device reads"
)]
mod volume_statistics_tests;

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit test counts device operations"
)]
mod long_log_tests;

#[cfg(test)]
mod pending_move_tests;

#[cfg(test)]
mod interrupted_move_tests;

#[cfg(test)]
mod pending_move_repair_tests;

#[cfg(test)]
mod mount_repair_tests;

#[cfg(test)]
mod directory_move_tests;

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit test counts device reads"
)]
mod block_scan_tests;

#[cfg(test)]
mod symlink_tests {
    use super::*;
    use file_system::{AccessFlags, DirectoryOperations, Path, SynchronousOperations};

    const CACHE_SIZE: usize = 256;

    #[test]
    fn persisted_link_kind_size_and_directory_entry_survive_remount() {
        let device = file_system::MemoryDevice::<512>::new_static(2048 * 512);
        let options = Options::new(CACHE_SIZE);
        FileSystem::format(device, options).unwrap();
        let filesystem = FileSystem::new(device, options).unwrap();
        let link = Path::from_str("/link");
        FileSystemOperations::create_file(&filesystem, link, &Attributes::new()).unwrap();

        let target = b"../data/target";
        let mut context = Context::new_empty();
        FileSystemOperations::lookup_file(
            &filesystem,
            &mut context,
            link,
            Flags::from(AccessFlags::Write),
        )
        .unwrap();
        assert_eq!(
            SynchronousOperations::write_sync(&filesystem, &mut context, target, 0).unwrap(),
            target.len()
        );
        AttributeOperations::set_attributes(
            &filesystem,
            &mut context,
            &Attributes::new().set_kind(Kind::SymbolicLink),
        )
        .unwrap();
        SynchronousOperations::flush_sync(&filesystem, &mut context).unwrap();
        BaseOperations::close(&filesystem, &mut context).unwrap();

        let mut attributes =
            Attributes::new().set_mask(AttributeFlags::Kind | AttributeFlags::Size);
        FileSystemOperations::get_attributes(&filesystem, link, &mut attributes).unwrap();
        assert_eq!(attributes.get_kind(), Some(&Kind::SymbolicLink));
        assert_eq!(attributes.get_size(), Some(&(target.len() as Size)));

        let mut directory = Context::new_empty();
        filesystem
            .lookup_directory(&mut directory, Path::ROOT)
            .unwrap();
        let mut found = None;
        while let Some(entry) = DirectoryOperations::read(&filesystem, &mut directory).unwrap() {
            if entry.name == "link" {
                found = Some(entry);
                break;
            }
        }
        let found = found.unwrap();
        assert_eq!(found.kind, Kind::SymbolicLink);
        assert_eq!(found.size, target.len() as Size);
        DirectoryOperations::close(&filesystem, &mut directory).unwrap();

        MountOperations::unmount(&filesystem).unwrap();
        drop(filesystem);
        let filesystem = FileSystem::new(device, options).unwrap();
        let mut attributes =
            Attributes::new().set_mask(AttributeFlags::Kind | AttributeFlags::Size);
        FileSystemOperations::get_attributes(&filesystem, link, &mut attributes).unwrap();
        assert_eq!(attributes.get_kind(), Some(&Kind::SymbolicLink));
        assert_eq!(attributes.get_size(), Some(&(target.len() as Size)));
    }
}
