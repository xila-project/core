use super::{convert_flags, convert_result, littlefs};
use crate::attributes::{InternalAttributes, drop_file_cache};
use crate::constants;
use alloc::{boxed::Box, ffi::CString};
use core::ffi::c_void;
use file_system::{
    AttributeFlags, Attributes, Flags, Inode, Kind as EntryKind, Path, Position, Size,
};
use io_error::{Kind, Result};

// LittleFS uses signed 32-bit offsets. Reject what it cannot represent
// instead of truncating, as a wrapped offset would read or overwrite the
// wrong bytes.
fn convert_position(position: &Position) -> Result<(i32, i32)> {
    let offset = match position {
        Position::Start(position) => i32::try_from(*position),
        Position::Current(position) => i32::try_from(*position),
        Position::End(position) => i32::try_from(*position),
    }
    .map_err(|_| Kind::FileTooLarge)?;
    let whence = match position {
        Position::Start(_) => constants::SEEK_START,
        Position::Current(_) => constants::SEEK_CURRENT,
        Position::End(_) => constants::SEEK_END,
    };
    Ok((offset, whence))
}

// One LittleFS call accepts at most i32::MAX bytes, as its byte count is a
// signed 32-bit value.
fn convert_length(length: usize) -> u32 {
    length.min(i32::MAX as usize) as u32
}

/// The largest contents of one save, which holds the mount: two blocks of 4 KiB.
pub const MAXIMUM_SAVE_SIZE: usize = 4096;

/// The result of an operation that changes an entry in one commit.
pub(crate) enum Saved {
    /// The volume holds the new state.
    Done,
    /// Nothing was written: the volume and LittleFS hold the previous state.
    Unchanged(Kind),
    /// An error came after the start of a metadata change. The volume can
    /// hold the commit or not, and the state in RAM can differ from it.
    Unknown(Kind),
}

/// The path and the attributes that a save stores.
pub(crate) struct Entry {
    pub(crate) path: CString,
    pub(crate) attributes: InternalAttributes,
}

pub(crate) struct File {
    internal_attributes: InternalAttributes,
    attributes: littlefs::lfs_attr,
    configuration: littlefs::lfs_file_config,
    file: littlefs::lfs_file_t,
}

// The open file context must stay small on devices with 256 KB of RAM. The
// attribute buffer it carries lives in the context for as long as the file is
// open: 160 bytes on 32-bit targets, 200 bytes on 64-bit hosts. The 32-bit
// devices align `u64` to 8 bytes. i686 aligns it to 4 bytes, so round up.
const _: () = assert!(
    core::mem::size_of::<File>().next_multiple_of(8)
        == if core::mem::size_of::<usize>() == 4 {
            160
        } else {
            200
        }
);

unsafe impl Send for File {}
unsafe impl Sync for File {}

impl File {
    pub(crate) fn lookup(
        file_system: &mut littlefs::lfs_t,
        path: &Path,
        flags: Flags,
    ) -> Result<Box<Self>> {
        let path = CString::new(path.as_str()).map_err(|_| Kind::InvalidArgument)?;

        let little_fs_flags = convert_flags(flags);

        let file = Self {
            internal_attributes: InternalAttributes::new(),
            file: littlefs::lfs_file_t::default(),
            attributes: littlefs::lfs_attr::default(),
            configuration: littlefs::lfs_file_config::default(),
        };

        let mut file = Box::new(file);

        file.attributes.type_ = InternalAttributes::IDENTIFIER;
        file.attributes.buffer = &mut file.internal_attributes as *mut _ as *mut c_void;
        file.attributes.size = core::mem::size_of::<InternalAttributes>() as u32;

        file.configuration.attr_count = 1;
        file.configuration.attrs = &mut file.attributes;

        unsafe {
            convert_result(littlefs::lfs_file_opencfg(
                file_system,
                &mut file.file,
                path.as_ptr(),
                little_fs_flags,
                &file.configuration,
            ))?;
        }
        file.internal_attributes.drop_later_version();

        // LittleFS marks a write open with configured attributes dirty so the
        // attributes are rewritten on close. When the open neither creates nor
        // truncates the file, drop that flag again: an open for writing that
        // writes nothing must not cost a metadata commit, and must not make the
        // other opens of the file stale. A file with an inode existed before.
        // Writes and truncates set the flag again, and the attributes are then
        // committed atomically with the data on sync or close.
        let write_access =
            (little_fs_flags as u32) & constants::FILE_ACCESS_MASK != constants::FILE_READ_ONLY;
        let created =
            little_fs_flags & constants::OPEN_CREATE != 0 && file.internal_attributes.inode == 0;
        if write_access && !created && little_fs_flags & constants::OPEN_TRUNCATE == 0 {
            file.file.flags &= !constants::FILE_DIRTY;
        }

        Ok(file)
    }

    /// Create an empty file in one commit, as [`crate::FileSystem`] does.
    #[cfg(test)]
    pub(crate) fn create(
        file_system: &mut littlefs::lfs_t,
        path: &Path,
        attributes: &Attributes,
    ) -> Result<()> {
        let entry = Self::prepare_save(file_system, path, attributes, 0, true)?;
        match Self::save(file_system, &entry, &[], true) {
            Saved::Done => Ok(()),
            Saved::Unchanged(error) | Saved::Unknown(error) => Err(error),
        }
    }

    /// Check a save and make its attributes. This writes nothing.
    ///
    /// For a replacement, the fields that the mask selects replace the stored
    /// ones, and the others stay. An entry without attributes gets the defaults.
    ///
    /// # Errors
    ///
    /// - [`Kind::FileTooLarge`]: more than [`MAXIMUM_SAVE_SIZE`] bytes.
    /// - [`Kind::IsADirectory`]: the entry is a directory.
    /// - [`Kind::InvalidArgument`]: the entry or `attributes` has another kind
    ///   than a regular file. An exclusive save refuses only a directory.
    pub(crate) fn prepare_save(
        file_system: &mut littlefs::lfs_t,
        path: &Path,
        attributes: &Attributes,
        length: usize,
        exclusive: bool,
    ) -> Result<Entry> {
        let path = CString::new(path.as_str()).map_err(|_| Kind::InvalidArgument)?;
        InternalAttributes::validate_attribute_mask(attributes.get_mask())?;
        if length > MAXIMUM_SAVE_SIZE {
            return Err(Kind::FileTooLarge);
        }

        // An exclusive save has no previous attributes to keep.
        let mut internal_attributes = InternalAttributes::new();
        if !exclusive {
            match internal_attributes.read(file_system, &path) {
                Ok(()) => match internal_attributes.kind()? {
                    EntryKind::File => {}
                    EntryKind::Directory => return Err(Kind::IsADirectory),
                    _ => return Err(Kind::InvalidArgument),
                },
                Err(Kind::NotFound | Kind::MissingAttribute) => {
                    internal_attributes = InternalAttributes::new();
                }
                Err(error) => return Err(error),
            }
        }
        internal_attributes.update_with_attributes(attributes)?;
        match internal_attributes.kind()? {
            EntryKind::File => {}
            EntryKind::Directory => return Err(Kind::InvalidArgument),
            // A replacement never changes the kind of an entry.
            _ if !exclusive => return Err(Kind::InvalidArgument),
            _ => {}
        }
        Ok(Entry {
            path,
            attributes: internal_attributes,
        })
    }

    /// Create or replace the regular file of `entry` with `contents` in one
    /// commit (`lfs_file_save`). A power cut leaves the previous or the new entry.
    ///
    /// [`Saved::Unchanged`] holds, for example:
    ///
    /// - [`Kind::AlreadyExists`]: `exclusive` is set and the path has an entry.
    /// - [`Kind::ResourceBusy`]: a handle with write access is open on the
    ///   file. Its close would store the old contents and attributes again.
    /// - [`Kind::NoSpace`]: the volume has no block for the contents.
    /// - An error of the device before the commit. The same mount continues.
    ///
    /// [`Saved::Unknown`] holds an error that came after the start of a
    /// metadata change (`committing` of `lfs_file_save`). The caller mounts
    /// the volume again and reads the entry with [`Self::holds`].
    pub(crate) fn save(
        file_system: &mut littlefs::lfs_t,
        entry: &Entry,
        contents: &[u8],
        exclusive: bool,
    ) -> Saved {
        let mut internal_attributes = entry.attributes.clone();
        let mut entry_attributes = littlefs::lfs_attr {
            type_: InternalAttributes::IDENTIFIER,
            buffer: &mut internal_attributes as *mut _ as *mut c_void,
            size: core::mem::size_of::<InternalAttributes>() as u32,
        };
        let configuration = littlefs::lfs_file_config {
            attr_count: 1,
            attrs: &mut entry_attributes,
            ..littlefs::lfs_file_config::default()
        };
        let mut committing = false;
        let result = convert_result(unsafe {
            littlefs::lfs_file_save(
                file_system,
                entry.path.as_ptr(),
                contents.as_ptr().cast(),
                contents.len() as u32,
                &configuration,
                exclusive,
                &mut committing,
            )
        });
        match result {
            Ok(_) => Saved::Done,
            Err(error) if committing => Saved::Unknown(error),
            Err(error) => Saved::Unchanged(error),
        }
    }

    /// Whether the volume of `file_system` holds exactly the attributes of
    /// `entry` and `contents`.
    pub(crate) fn holds(
        file_system: &mut littlefs::lfs_t,
        entry: &Entry,
        contents: &[u8],
    ) -> Result<bool> {
        let (path, attributes) = (&entry.path, &entry.attributes);
        let mut stored = InternalAttributes::new();
        match stored.read(file_system, path) {
            Ok(()) => {}
            Err(Kind::NotFound | Kind::MissingAttribute) => return Ok(false),
            Err(error) => return Err(error),
        }
        if stored.as_bytes() != attributes.as_bytes() {
            return Ok(false);
        }

        let mut file = littlefs::lfs_file_t::default();
        let configuration = littlefs::lfs_file_config::default();
        convert_result(unsafe {
            littlefs::lfs_file_opencfg(
                file_system,
                &mut file,
                path.as_ptr(),
                constants::OPEN_READ_ONLY,
                &configuration,
            )
        })?;
        let compared: Result<bool> = (|| {
            let mut remaining = contents;
            let mut chunk = [0u8; 64];
            loop {
                let count = convert_result(unsafe {
                    littlefs::lfs_file_read(
                        file_system,
                        &mut file,
                        chunk.as_mut_ptr().cast(),
                        chunk.len() as u32,
                    )
                })? as usize;
                if count == 0 {
                    return Ok(remaining.is_empty());
                }
                if count > remaining.len() || chunk[..count] != remaining[..count] {
                    return Ok(false);
                }
                remaining = &remaining[count..];
            }
        })();
        let closed = convert_result(unsafe { littlefs::lfs_file_close(file_system, &mut file) });
        let equal = compared?;
        closed?;
        Ok(equal)
    }

    pub(crate) fn inode_mut(&mut self) -> &mut Inode {
        &mut self.internal_attributes.inode
    }

    /// Whether the file has write access and is from a mount that the driver
    /// replaced (`MountedFileSystem::mount_again`). Its data is lost.
    pub(crate) fn is_detached(&self) -> bool {
        self.file.flags & constants::FILE_DETACHED != 0
    }

    /// Each use of a detached file is an error, but its close.
    ///
    /// Not inlined: flash memory is more important here than the time of one
    /// call.
    #[inline(never)]
    fn check_attached(&self) -> Result<()> {
        if self.is_detached() {
            return Err(Kind::InputOutput);
        }
        Ok(())
    }

    /// Whether another open changed the file, so that this one holds old
    /// contents (`LFS_F_DUSTY`). The program must open the file again.
    ///
    /// A removed file is dusty too, to keep its blocks. It has no other open
    /// that could hold newer data (xila-project/core#1634).
    fn is_stale(&self) -> bool {
        self.file.flags & constants::FILE_DUSTY != 0 && self.file.m.pair != [u32::MAX; 2]
    }

    pub(crate) fn get_attributes(
        &mut self,
        file_system: &mut littlefs::lfs_t,
        attributes: &mut Attributes,
    ) -> Result<()> {
        let requested = attributes.get_mask();
        self.internal_attributes.update_attributes(attributes)?;

        if requested.contains(AttributeFlags::Size) {
            let size =
                convert_result(unsafe { littlefs::lfs_file_size(file_system, &mut self.file) })?;
            *attributes = attributes.clone().set_size(size as Size);
        }

        Ok(())
    }

    pub(crate) fn set_attributes(
        &mut self,
        file_system: &mut littlefs::lfs_t,
        attributes: &Attributes,
    ) -> Result<()> {
        let mask = attributes.get_mask();
        if mask.is_empty() {
            return Ok(());
        }
        self.check_attached()?;
        InternalAttributes::validate_attribute_mask(mask.difference(AttributeFlags::Size))?;

        // Read-only opens cannot persist configured attributes. Never report a
        // successful chmod that disappears when the descriptor closes.
        if self.file.flags & constants::FILE_ACCESS_MASK == constants::FILE_READ_ONLY {
            return Err(Kind::Unsupported);
        }
        // sync skips errored files and commits data together with attributes.
        // A dusty independent open has stale data; callers must reopen it.
        if self.file.flags & constants::FILE_ERRORED != 0 {
            return Err(Kind::InputOutput);
        }
        if self.is_stale() {
            return Err(Kind::ResourceBusy);
        }
        if let Some(size) = attributes.get_size() {
            // LittleFS uses signed 32-bit offsets and limits file sizes accordingly.
            let size = i32::try_from(*size).map_err(|_| Kind::FileTooLarge)?;
            convert_result(unsafe {
                littlefs::lfs_file_truncate(file_system, &mut self.file, size as u32)
            })?;
        }
        // Only time changes are deferred on a handle with pending state (a
        // write sets LFS_F_WRITING, a truncate or this call LFS_F_DIRTY): they
        // ride along with that data on the next sync or close instead of
        // costing an extra commit per write. Everything else (owner, group,
        // permissions, kind, size) is committed at once, so path-level stat
        // and other openers see it immediately. Checking only LFS_F_DIRTY for
        // the pending state would sync after every write, as lfs_file_write
        // sets LFS_F_WRITING only.
        const TIME_FLAGS: AttributeFlags = AttributeFlags::CreationTime
            .union(AttributeFlags::AccessTime)
            .union(AttributeFlags::ModificationTime)
            .union(AttributeFlags::StatusTime);
        let already_pending = self.file.flags & constants::FILE_PENDING != 0;
        let time_only = mask.difference(TIME_FLAGS).is_empty();
        let defer = already_pending && time_only;
        let previous = self.internal_attributes.clone();
        self.internal_attributes
            .update_with_attributes(attributes)?;
        self.file.flags |= constants::FILE_DIRTY;
        if !defer {
            // Without pending data, the stored contents stay the same. The other
            // opens must not become stale.
            if !already_pending {
                self.file.flags |= constants::FILE_SAME_DATA;
            }
            let result =
                convert_result(unsafe { littlefs::lfs_file_sync(file_system, &mut self.file) });
            self.file.flags &= !constants::FILE_SAME_DATA;
            if let Err(error) = result {
                self.internal_attributes = previous;
                return Err(error);
            }
            // Publish only after a successful commit. A failed commit must not
            // make independent contexts report a metadata change as successful.
            let current = self.internal_attributes.clone();
            crate::open_metadata::synchronize(file_system, &self.file, &current);
        }
        Ok(())
    }

    pub(crate) fn close_without_sync(&mut self, file_system: &mut littlefs::lfs_t) -> Result<()> {
        // Native handles can retain stale metadata after a failed rename.
        // Close releases the handle when FILE_ERRORED prevents it from syncing.
        let pending = self.file.flags & constants::FILE_PENDING != 0;
        self.file.flags |= constants::FILE_ERRORED;
        convert_result(unsafe { littlefs::lfs_file_close(file_system, &mut self.file) })?;
        if pending {
            return Err(Kind::InputOutput);
        }
        Ok(())
    }

    pub(crate) fn close(&mut self, file_system: &mut littlefs::lfs_t) -> Result<()> {
        unsafe {
            // Publish this handle's metadata to the other open handles only
            // when it had pending state: a clean handle (for example a
            // read-only one) holds a possibly stale copy, and publishing it
            // would revert times another handle has pending.
            let pending = self.file.flags & constants::FILE_PENDING != 0;
            let mut result: Result<()> = Ok(());
            if self.file.flags & constants::FILE_ERRORED == 0 {
                result = convert_result(littlefs::lfs_file_sync(file_system, &mut self.file))
                    .map(|_| ());
                if result.is_ok() && pending {
                    // The close below commits pending data and attributes
                    // atomically; publish them to the other open handles first.
                    let current = self.internal_attributes.clone();
                    crate::open_metadata::synchronize(file_system, &self.file, &current);
                }
            }
            let close = convert_result(littlefs::lfs_file_close(file_system, &mut self.file));
            result?;
            close?;
        }

        Ok(())
    }

    pub(crate) fn read(
        &mut self,
        file_system: &mut littlefs::lfs_t,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> Result<usize> {
        self.check_attached()?;
        let position = i32::try_from(absolute_position).map_err(|_| Kind::FileTooLarge)?;
        let result = unsafe {
            convert_result(littlefs::lfs_file_seek(
                file_system,
                &mut self.file,
                position,
                constants::SEEK_START,
            ))
            .and_then(|_| {
                convert_result(littlefs::lfs_file_read(
                    file_system,
                    &mut self.file,
                    buffer.as_mut_ptr() as *mut _,
                    convert_length(buffer.len()),
                ))
            })
        };
        if result.is_err() {
            // The data of a file is read through the cache of the file. A
            // failed read leaves stale bytes in it, and a retried read at the
            // same position would return them.
            drop_file_cache(&mut self.file);
        }

        Ok(result? as _)
    }

    /// Calculate the number of free blocks that a write can use. The result is
    /// zero if the write stays in the current block or in the metadata.
    #[cfg(feature = "stepped_block_scan")]
    pub(crate) fn blocks_for_write(
        &self,
        file_system: &littlefs::lfs_t,
        position: Size,
        length: usize,
    ) -> u32 {
        let file = &self.file;
        let end = position.saturating_add(length as Size);
        if length == 0 || end > i32::MAX as Size {
            return 0;
        }
        let size = Size::from(file.ctz.size);
        // SAFETY: a mounted file system owns its configuration.
        let block_size = Size::from(unsafe { (*file_system.cfg).block_size });

        let first = if file.flags & constants::FILE_INLINE != 0 {
            if end.max(size) <= Size::from(file_system.inline_max) {
                return 0;
            }
            0
        } else if file.flags & constants::FILE_WRITING != 0 && Size::from(file.pos) == position {
            let current_block_end = position + block_size - Size::from(file.off);
            if end <= current_block_end {
                return 0;
            }
            current_block_end
        } else {
            // A write after the end also fills the gap.
            position.min(size)
        };
        // One more block for the pointers in the blocks and for the metadata.
        ((end - first).div_ceil(block_size) + 1) as u32
    }

    /// Whether the file refuses a write.
    pub(crate) fn check_write(&self) -> Result<()> {
        self.check_attached()?;
        // After a failed write, the cache of the file can hold a part of a
        // block. A second write then programs data over the block addresses,
        // and LittleFS returns success for a damaged file
        // (xila-project/core#1596). The program must open the file again: it
        // has the contents of its last successful flush.
        if self.file.flags & constants::FILE_ERRORED != 0 {
            return Err(Kind::InputOutput);
        }
        // A write clears `LFS_F_DUSTY`, but the file still uses its old blocks.
        // Other files would then get them (xila-project/core#1577).
        if self.is_stale() {
            return Err(Kind::ResourceBusy);
        }
        Ok(())
    }

    pub(crate) fn write(
        &mut self,
        file_system: &mut littlefs::lfs_t,
        buffer: &[u8],
        absolute_position: Size,
    ) -> Result<usize> {
        let position = i32::try_from(absolute_position).map_err(|_| Kind::FileTooLarge)?;
        // A zero-byte write is not a mutation: it must not dirty the file and
        // must not trigger a metadata commit on close.
        if buffer.is_empty() {
            return Ok(0);
        }
        self.check_write()?;
        let bytes_written = unsafe {
            convert_result(littlefs::lfs_file_seek(
                file_system,
                &mut self.file,
                position,
                constants::SEEK_START,
            ))?;

            convert_result(littlefs::lfs_file_write(
                file_system,
                &mut self.file,
                buffer.as_ptr() as *const _,
                convert_length(buffer.len()),
            ))?
        };

        Ok(bytes_written as _)
    }

    pub(crate) fn set_position(
        &mut self,
        file_system: &mut littlefs::lfs_t,
        _: Size,
        position: &Position,
    ) -> Result<Size> {
        self.check_attached()?;
        let (offset, whence) = convert_position(position)?;

        let offset = unsafe {
            convert_result(littlefs::lfs_file_seek(
                file_system,
                &mut self.file,
                offset,
                whence,
            ))?
        };

        Ok(offset as _)
    }

    pub(crate) fn flush(&mut self, file_system: &mut littlefs::lfs_t) -> Result<()> {
        self.check_attached()?;
        // A file without changes has no data to store. Its synchronization
        // clears `LFS_F_DUSTY`: other files would then get the blocks it reads.
        if self.file.flags & constants::FILE_PENDING == 0 {
            return Ok(());
        }
        // Publish only when this handle had pending state before the sync: a
        // clean handle's copy may be stale and must not revert another
        // handle's pending metadata.
        let pending = self.file.flags & constants::FILE_PENDING != 0;
        unsafe {
            convert_result(littlefs::lfs_file_sync(file_system, &mut self.file))?;
        }
        if pending {
            // The sync committed the attribute buffer together with the data;
            // publish it to the other open handles of the same object.
            let current = self.internal_attributes.clone();
            crate::open_metadata::synchronize(file_system, &self.file, &current);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_write_and_seek_reject_positions_above_32_bits() {
        let device = file_system::MemoryDevice::<512>::new_static(512 * 128);
        let fs = crate::FileSystem::new_format(device, crate::Options::new(256)).unwrap();
        fs.operation(|native| {
            let path = Path::new("/positions");
            File::create(native, path, &Attributes::new())?;
            let mut file = File::lookup(native, path, file_system::AccessFlags::READ_WRITE.into())?;

            assert_eq!(file.write(native, b"Xila", 0)?, 4);

            let mut buffer = [0u8; 4];
            for position in [1u64 << 31, (1u64 << 32) + 100] {
                assert_eq!(
                    file.read(native, &mut buffer, position),
                    Err(Kind::FileTooLarge)
                );
                assert_eq!(
                    file.write(native, b"oops", position),
                    Err(Kind::FileTooLarge)
                );
                assert_eq!(
                    file.set_position(native, 0, &Position::Start(position)),
                    Err(Kind::FileTooLarge)
                );
            }

            // A write at 2^32 + 100 that wrapped to 32 bits would land at offset 100
            // and grow the file. The file must still hold its 4 bytes only.
            assert_eq!(file.read(native, &mut buffer, 0)?, 4);
            assert_eq!(&buffer, b"Xila");
            assert_eq!(file.read(native, &mut buffer, 4)?, 0);
            assert_eq!(file.read(native, &mut buffer, 100)?, 0);
            file.close(native)
        })
        .unwrap();
    }

    #[test]
    fn errored_handle_rejects_metadata_without_publishing_cached_changes() {
        let device = file_system::MemoryDevice::<512>::new_static(512 * 128);
        let fs = crate::FileSystem::new_format(device, crate::Options::new(256)).unwrap();
        fs.operation(|native| {
            let path = Path::new("/errored");
            File::create(native, path, &Attributes::new())?;
            let mut file = File::lookup(native, path, file_system::AccessFlags::READ_WRITE.into())?;
            let original = file.internal_attributes.permissions;
            // Fault state left by LittleFS after a failed write/commit. Its
            // sync function returns success immediately in this state.
            file.file.flags |= constants::FILE_ERRORED;
            assert_eq!(
                file.set_attributes(
                    native,
                    &Attributes::new().set_permissions(file_system::Permissions::ALL_FULL)
                ),
                Err(Kind::InputOutput)
            );
            assert_eq!(file.internal_attributes.permissions, original);
            file.close(native)
        })
        .unwrap();
    }
}
