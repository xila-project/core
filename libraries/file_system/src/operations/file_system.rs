use crate::{
    Attributes, Context, DirectoryOperations, FileOperations, Flags, MountOperations, Path,
};
use io_error::Result;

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
    /// backends that implement [`Self::supports_directory_entry_operations`]
    /// satisfy this contract. Backends using the default (`false`) are rejected
    /// before dispatch during confined lookups.
    fn supports_confined_namespace(&self) -> bool {
        self.supports_directory_entry_operations()
    }

    /// Return whether this backend operates on single normal entry names
    /// relative to an already-opened directory [`Context`].
    ///
    /// When `true`, the virtual file system traverses components using opened
    /// directory handles and never asks the backend to re-resolve multi-component
    /// parent paths after checks.
    fn supports_directory_entry_operations(&self) -> bool {
        false
    }

    /// Open a child directory entry `name` inside the opened `parent`
    /// directory into `context`, without following symbolic links.
    ///
    /// `name` must be a single normal entry name without separators or dot
    /// segments.
    fn lookup_directory_entry(
        &self,
        _parent: &Context,
        _name: &str,
        _context: &mut Context,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Open a child regular file `name` inside the opened `parent` directory
    /// into `context`, without following symbolic links.
    fn lookup_file_entry(
        &self,
        _parent: &Context,
        _name: &str,
        _context: &mut Context,
        _flags: Flags,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Create a child directory `name` inside the opened `parent` directory,
    /// persisting `attributes` with the new entry where the backend can.
    fn create_directory_entry(
        &self,
        _parent: &Context,
        _name: &str,
        _attributes: &Attributes,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Create a child regular file `name` inside the opened `parent` directory,
    /// persisting `attributes` with the new entry where the backend can.
    fn create_file_entry(
        &self,
        _parent: &Context,
        _name: &str,
        _attributes: &Attributes,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Remove a child entry `name` inside the opened `parent` directory
    /// without following symbolic links.
    fn remove_entry(&self, _parent: &Context, _name: &str) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Rename `source_name` inside `source_parent` to `destination_name` inside
    /// `destination_parent` without following symbolic links. Reject a move
    /// into the source directory or one of its descendants.
    fn rename_entry(
        &self,
        _source_parent: &Context,
        _source_name: &str,
        _destination_parent: &Context,
        _destination_name: &str,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Create `new_name` inside `new_parent` as a hard link to `existing_name`
    /// inside `existing_parent` without following symbolic links.
    fn link_entry(
        &self,
        _existing_parent: &Context,
        _existing_name: &str,
        _new_parent: &Context,
        _new_name: &str,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Create a symbolic link named `name` inside the opened `parent`
    /// directory pointing to `target`, persisting `attributes` with the new
    /// entry where the backend can.
    fn create_symlink_entry(
        &self,
        _target: &Path,
        _parent: &Context,
        _name: &str,
        _attributes: &Attributes,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Read the target of symbolic link `name` inside the opened `parent`
    /// directory into `buffer` without following it.
    fn read_symlink_entry(
        &self,
        _parent: &Context,
        _name: &str,
        _buffer: &mut [u8],
    ) -> Result<usize> {
        Err(io_error::Kind::Unsupported)
    }

    /// Populate `attributes` for child entry `name` inside the opened `parent`
    /// directory without following symbolic links.
    fn get_entry_attributes(
        &self,
        _parent: &Context,
        _name: &str,
        _attributes: &mut Attributes,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Update `attributes` for child entry `name` inside the opened `parent`
    /// directory without following symbolic links.
    fn set_entry_attributes(
        &self,
        _parent: &Context,
        _name: &str,
        _attributes: &Attributes,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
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
    ///
    /// LittleFS costs two commits for a directory: the entry commit, then the
    /// attributes commit (`lfs_mkdir` has no attribute configuration).
    fn create_directory(&self, path: &Path, attributes: &Attributes) -> Result<()>;

    /// Create a regular file at `path`, persisting `attributes` with the new
    /// entry in the same commit as the entry creation where the backend can.
    ///
    /// LittleFS costs two commits for a file: the entry commit, then the
    /// struct+attributes commit, which carries the custom attributes
    /// atomically with the file through `lfs_file_config.attrs`. See
    /// [`Self::create_directory`] for the mask contract.
    fn create_file(&self, path: &Path, attributes: &Attributes) -> Result<()>;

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
