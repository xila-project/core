use crate::{
    Attributes, Context, DirectoryOperations, FileOperations, Flags, MountOperations, Path,
};
use io_error::Result;

/// The largest contents of [`FileSystemOperations::save_file`], in bytes.
///
/// A save writes its contents in one call that does not yield.
pub const MAXIMUM_SAVE_SIZE: usize = 4096;

pub trait FileSystemOperations: FileOperations + DirectoryOperations + MountOperations {
    /// Report whether this mount uses the given block device as its backing storage.
    /// Block-backed implementations must provide this check when storage formatting is enabled.
    #[cfg(feature = "storage-format")]
    fn uses_block_device(&self, _device: &dyn crate::DirectBlockDevice) -> Result<bool> {
        Ok(false)
    }

    /// Read the size and the free space of the volume.
    ///
    /// A backend without a fixed size, such as a file system in the heap, keeps
    /// the default implementation. It reports [`io_error::Kind::Unsupported`].
    /// A backend must not return zero for a value that it does not know.
    ///
    /// The call can read all the metadata of the volume without a yield.
    /// It does not check the volume: damaged metadata can give a wrong count.
    #[cfg(feature = "volume_statistics")]
    fn get_volume_statistics(&self) -> Result<crate::VolumeStatistics> {
        Err(io_error::Kind::Unsupported)
    }

    /// Do one short step of the work that a write of `length` bytes at
    /// `position` needs before it can start, such as a search for free blocks.
    ///
    /// Return `true` while more steps are necessary. The caller lets other
    /// tasks run between two steps. The steps are optional: a write without
    /// them, or after other operations, does the remaining work itself.
    ///
    /// # Errors
    ///
    /// Returns [`io_error::Kind::NoSpace`] if the volume has no space for the
    /// write. The open file stays usable. The write reports all other errors.
    #[cfg(feature = "stepped_block_scan")]
    fn prepare_write(
        &self,
        _context: &mut crate::Context,
        _position: crate::Size,
        _length: usize,
    ) -> Result<bool> {
        Ok(false)
    }

    /// Return whether this backend enforces confined, non-following namespace
    /// semantics for operations beneath a directory root.
    ///
    /// In-process storage backends with no native symlink traversal and
    /// backends with [`crate::DirectoryEntryOperations`] satisfy this contract.
    /// Backends using the default (`false`) are rejected before dispatch during
    /// confined lookups.
    fn supports_confined_namespace(&self) -> bool {
        false
    }

    /// Return the operations on the entries of an open directory, if the backend has them.
    ///
    /// The virtual file system then gives this backend only the path of the root.
    #[cfg(feature = "directory_entry_operations")]
    fn directory_entry_operations(&self) -> Option<&dyn crate::DirectoryEntryOperations> {
        None
    }

    /// Create a symbolic link without resolving its target, persisting
    /// `attributes` with the new entry where the backend can. Backends that do
    /// not support native links or a durable Xila link representation may keep
    /// the default implementation.
    fn create_symlink(&self, _target: &Path, _link: &Path, _attributes: &Attributes) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Create `new` as an additional directory entry for the existing,
    /// non-directory object at `existing`, sharing its data. Backends without
    /// hard links (including LittleFS) keep the default implementation, which
    /// reports [`io_error::Kind::Unsupported`].
    fn link(&self, _existing: &Path, _new: &Path) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Copy the stored target of a symbolic link into a caller-owned buffer.
    /// This operation must inspect the final directory entry without following it.
    fn read_symlink(&self, _link: &Path, _buffer: &mut [u8]) -> Result<usize> {
        Err(io_error::Kind::Unsupported)
    }

    /// Return the fields this backend can accept through `set_attributes`.
    ///
    /// This is a capability hint for VFS-managed default metadata during file
    /// creation and open. Explicit attribute mutations still call
    /// `set_attributes` and receive the backend's normal errors. Existing
    /// implementations default to the historical all-fields behavior.
    fn writable_attributes(&self) -> crate::AttributeFlags {
        crate::AttributeFlags::all()
    }

    /// Return the fields that are stored durably by this filesystem.
    ///
    /// The VFS uses this to select representations that rely on metadata
    /// surviving an unmount and remount. A writable field is not necessarily
    /// persistent (for example, a synthesized host attribute).
    fn persistent_attributes(&self) -> crate::AttributeFlags {
        crate::AttributeFlags::empty()
    }

    fn lookup_directory(&self, context: &mut Context, path: &Path) -> Result<()>;

    fn lookup_file(&self, context: &mut Context, path: &Path, flags: Flags) -> Result<()>;

    /// Create a directory at `path`, persisting `attributes` with the new
    /// entry in the same commit as the entry creation where the backend can.
    ///
    /// `attributes.get_mask()` selects the fields to persist; callers pass the
    /// mask already intersected with [`Self::writable_attributes`]. The backend
    /// must apply or ignore the full mask at creation: the caller no longer
    /// rewrites fields afterwards. An empty mask persists the backend defaults.
    fn create_directory(&self, path: &Path, attributes: &Attributes) -> Result<()>;

    /// Create a regular file at `path`, persisting `attributes` with the new
    /// entry in the same commit as the entry creation where the backend can.
    /// See [`Self::create_directory`] for the mask contract.
    fn create_file(&self, path: &Path, attributes: &Attributes) -> Result<()>;

    /// Create or replace the regular file at `path` in one step: a power cut
    /// leaves the previous entry or the complete new one, with `contents` and
    /// with `attributes`.
    ///
    /// For a replacement, the fields of `attributes` that the mask selects
    /// replace the stored ones, and the others stay. With `exclusive`, an
    /// existing entry is an error. A file that is open for reading keeps the
    /// previous contents until it closes.
    ///
    /// A backend that cannot give this guarantee keeps the default
    /// implementation. It must not write the file in several steps instead.
    ///
    /// # Errors
    ///
    /// - [`io_error::Kind::Unsupported`]: the backend has no such operation.
    /// - [`io_error::Kind::AlreadyExists`]: `exclusive` is set and the path
    ///   has an entry.
    /// - [`io_error::Kind::IsADirectory`], [`io_error::Kind::InvalidArgument`]:
    ///   the entry is not a regular file, or `attributes` gives another kind.
    /// - [`io_error::Kind::ResourceBusy`]: the file is open for writing.
    /// - [`io_error::Kind::FileTooLarge`]: `contents` has more than
    ///   [`MAXIMUM_SAVE_SIZE`] bytes.
    /// - [`io_error::Kind::InvalidState`]: the device failed and the entry
    ///   could not be read back. The volume holds the previous or the new
    ///   state: read the file again before you rely on one of them.
    /// - Each other error, also [`io_error::Kind::NoSpace`] and an error of
    ///   the device: the volume holds the previous state.
    fn save_file(
        &self,
        _path: &Path,
        _attributes: &Attributes,
        _contents: &[u8],
        _exclusive: bool,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Remove a file or directory from the file system.
    ///
    /// Permanently deletes the specified file or directory. For directories,
    /// they must be empty before they can be removed.
    ///
    /// # Arguments
    ///
    /// * `context` - File system context
    /// * `path` - Path to the file or directory to remove
    ///
    /// # Returns
    ///
    /// * `Ok(())` - File or directory successfully removed
    /// * `Err(io_error::Kind)` - Error during removal
    ///
    /// # Errors
    ///
    /// * [`io_error::Kind::NotFound`] - File or directory doesn't exist
    /// * [`io_error::Kind::PermissionDenied`] - Insufficient permissions
    /// * [`io_error::Kind::DirectoryNotEmpty`] - Directory contains files
    /// * [`io_error::Kind::ResourceBusy`] - File is currently in use
    fn remove(&self, path: &Path) -> Result<()>;

    /// Rename or move a file or directory.
    ///
    /// Changes the name or location of a file or directory. This can be used
    /// for both renaming within the same directory and moving between directories.
    ///
    /// # Arguments
    ///
    /// * `context` - File system context
    /// * `source` - Current path of the file or directory
    /// * `destination` - New path for the file or directory
    ///
    /// # Returns
    ///
    /// * `Ok(())` - File or directory successfully renamed/moved
    /// * `Err(io_error::Kind)` - Error during rename operation
    ///
    /// # Errors
    ///
    /// * [`io_error::Kind::NotFound`] - Source file doesn't exist
    /// * [`io_error::Kind::AlreadyExists`] - Destination already exists
    /// * [`io_error::Kind::PermissionDenied`] - Insufficient permissions
    fn rename(&self, source: &Path, destination: &Path) -> Result<()>;

    // - Directory

    // - Statistics

    /// Populate the requested attributes for a path.
    ///
    /// On entry, `attributes.get_mask()` selects the fields requested by the
    /// caller. On success, the mask must contain only fields that were both
    /// requested and populated with meaningful values. Backends may omit
    /// unavailable fields; they must not fabricate values to satisfy a request.
    /// An empty mask is a successful no-op.
    fn get_attributes(&self, path: &Path, attributes: &mut Attributes) -> Result<()>;

    /// Change the fields selected by `attributes.get_mask()` for a path.
    ///
    /// An empty mask is a successful no-op. If any requested field is
    /// unsupported, the operation must return [`io_error::Kind::Unsupported`]
    /// before changing any supported field. A later backend I/O or permission
    /// failure may occur after an earlier supported field was changed; this
    /// operation does not promise rollback for such failures.
    fn set_attributes(&self, path: &Path, attributes: &Attributes) -> Result<()>;
}
