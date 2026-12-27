use core::{
    ffi::{CStr, c_char},
    mem::MaybeUninit,
};

use crate::{
    attributes::InternalAttributes,
    constants,
    error::convert_result,
    file::{Entry as NewEntry, Saved},
    littlefs,
};
use alloc::{borrow::ToOwned, boxed::Box, ffi::CString, string::ToString};
use file_system::{AttributeFlags, Attributes, Entry, Kind, Path, PathOwned, Size, Time};
use io_error::Result;

pub(crate) struct Directory {
    directory: littlefs::lfs_dir_t,
    path: PathOwned,
}

unsafe impl Send for Directory {}
unsafe impl Sync for Directory {}

impl Directory {
    /// Check the creation of a directory and make the attributes that it
    /// stores. This writes nothing.
    pub(crate) fn prepare_create(path: &Path, attributes: &Attributes) -> Result<NewEntry> {
        let path = CString::new(path.as_str()).map_err(|_| io_error::Kind::InvalidArgument)?;
        InternalAttributes::validate_attribute_mask(attributes.get_mask())?;

        let mut internal_attributes = InternalAttributes::from_attributes(attributes);
        if !attributes.get_mask().contains(AttributeFlags::Kind) {
            internal_attributes.kind = Kind::Directory as u8;
        }
        Ok(NewEntry {
            path,
            attributes: internal_attributes,
        })
    }

    /// Create a directory. The commit that adds it to its parent also stores
    /// the attributes (`lfs_mkdir_attributes`), so the directory never exists
    /// without its owner and permissions.
    ///
    /// After [`Saved::Unknown`], the caller mounts the volume again and reads
    /// the entry with [`Self::holds`], as for [`crate::File::save`].
    pub(crate) fn create(file_system: &mut littlefs::lfs_t, entry: &NewEntry) -> Saved {
        let mut internal_attributes = entry.attributes.clone();
        let entry_attributes = littlefs::lfs_attr {
            type_: InternalAttributes::IDENTIFIER,
            buffer: (&mut internal_attributes as *mut InternalAttributes).cast(),
            size: size_of::<InternalAttributes>() as u32,
        };
        let mut committing = false;
        let result = convert_result(unsafe {
            littlefs::lfs_mkdir_attributes(
                file_system,
                entry.path.as_ptr(),
                &entry_attributes,
                1,
                &mut committing,
            )
        });
        match result {
            Ok(_) => Saved::Done,
            Err(error) if committing => Saved::Unknown(error),
            Err(error) => Saved::Unchanged(error),
        }
    }

    /// Whether the volume of `file_system` holds the directory of `entry`
    /// with exactly its attributes.
    pub(crate) fn holds(file_system: &mut littlefs::lfs_t, entry: &NewEntry) -> Result<bool> {
        let mut stored = InternalAttributes::new();
        match stored.read(file_system, &entry.path) {
            Ok(()) => Ok(stored.as_bytes() == entry.attributes.as_bytes()),
            Err(io_error::Kind::NotFound | io_error::Kind::MissingAttribute) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn lookup(file_system: &mut littlefs::lfs_t, path: &Path) -> Result<Box<Self>> {
        let path_owned = path.to_owned();
        let path = CString::new(path.as_str()).unwrap();

        let directory = Self {
            directory: littlefs::lfs_dir_t::default(),
            path: path_owned,
        };
        let mut directory = Box::new(directory);

        convert_result(unsafe {
            littlefs::lfs_dir_open(file_system, &mut directory.directory, path.as_ptr())
        })?;

        Ok(directory)
    }

    /// The path that opened the directory. It does not follow a rename.
    pub(crate) fn path(&self) -> &Path {
        self.path.as_ref()
    }

    pub(crate) fn set_attributes(&self, attributes: &Attributes) -> Result<()> {
        if attributes.get_mask().is_empty() {
            Ok(())
        } else {
            Err(io_error::Kind::Unsupported)
        }
    }

    /// A directory from a mount that the driver replaced
    /// (`MountedFileSystem::mount_again`) has a null metadata pair. Each use
    /// of it is an error, but its close: the program must open the directory
    /// again. LittleFS gives a null pair to no other open directory.
    ///
    /// Not inlined: flash memory is more important here than the time of one
    /// call.
    #[inline(never)]
    fn check_attached(&self) -> Result<()> {
        if self.directory.m.pair == [u32::MAX; 2] {
            return Err(io_error::Kind::InputOutput);
        }
        Ok(())
    }

    pub(crate) fn rewind(&mut self, file_system: &mut littlefs::lfs_t) -> Result<()> {
        self.check_attached()?;
        convert_result(unsafe { littlefs::lfs_dir_rewind(file_system, &mut self.directory) })?;

        Ok(())
    }

    pub(crate) fn get_position(&mut self, file_system: &mut littlefs::lfs_t) -> Result<Size> {
        self.check_attached()?;
        let offset =
            convert_result(unsafe { littlefs::lfs_dir_tell(file_system, &mut self.directory) })?;

        Ok(offset as _)
    }

    pub(crate) fn set_position(
        &mut self,
        file_system: &mut littlefs::lfs_t,
        position: Size,
    ) -> Result<()> {
        // LittleFS directory positions are unsigned 32-bit offsets. Reject what
        // it cannot represent instead of truncating, as a wrapped position
        // would resume the listing at the wrong entry.
        let position = u32::try_from(position).map_err(|_| io_error::Kind::FileTooLarge)?;
        self.check_attached()?;
        convert_result(unsafe {
            littlefs::lfs_dir_seek(file_system, &mut self.directory, position)
        })?;

        Ok(())
    }

    /// Read the next entry. Skips each entry whose name no path can hold.
    pub(crate) fn read(&mut self, file_system: &mut littlefs::lfs_t) -> Result<Option<Entry>> {
        self.check_attached()?;
        let mut informations = MaybeUninit::<littlefs::lfs_info>::uninit();

        let (informations, name) = loop {
            let result = unsafe {
                littlefs::lfs_dir_read(file_system, &mut self.directory, informations.as_mut_ptr())
            };

            if result == 0 {
                return Ok(None);
            }

            convert_result(result)?;

            // SAFETY: `lfs_dir_read` clears the whole structure before it
            // fills an entry.
            let informations = unsafe { informations.assume_init_ref() };

            if let Some(name) = get_entry_name(&informations.name) {
                break (informations, name.to_string());
            }

            log::warning!("Skipped a LittleFS entry with an invalid name");
        };

        let entry_path = Self::resolve_entry_path(&self.path, &name)?;
        let mut stored_attributes = InternalAttributes::new();
        let result = stored_attributes.read(file_system, &entry_path);
        let (inode, modification, has_attributes) = match result {
            Ok(()) => (
                stored_attributes.inode,
                stored_attributes.modification,
                true,
            ),
            Err(io_error::Kind::MissingAttribute) => (0, Time::new(0), false),
            Err(error) => return Err(error),
        };

        let r#type = if informations.type_ == constants::TYPE_DIRECTORY {
            Kind::Directory
        } else if has_attributes && stored_attributes.kind()? == Kind::SymbolicLink {
            Kind::SymbolicLink
        } else {
            Kind::File
        };

        let entry = Entry::new(inode, name, r#type, informations.size as _, modification);

        Ok(Some(entry))
    }

    fn resolve_entry_path(directory: &Path, name: &str) -> Result<CString> {
        match name {
            "." => {
                let target = if directory.is_empty() {
                    "/"
                } else {
                    directory.as_str()
                };
                CString::new(target).map_err(|_| io_error::Kind::InvalidArgument)
            }
            ".." => {
                let mut components = alloc::vec::Vec::new();
                for component in directory.as_str().split('/') {
                    match component {
                        "" | "." => {}
                        ".." => {
                            components.pop();
                        }
                        other => components.push(other),
                    }
                }
                components.pop();
                if components.is_empty() {
                    CString::new("/").map_err(|_| io_error::Kind::InvalidArgument)
                } else {
                    let mut parent = alloc::string::String::new();
                    for component in components {
                        parent.push('/');
                        parent.push_str(component);
                    }
                    CString::new(parent).map_err(|_| io_error::Kind::InvalidArgument)
                }
            }
            _ => {
                let entry_path = directory
                    .join(Path::from_str(name))
                    .ok_or(io_error::Kind::InvalidPath)?;
                CString::new(entry_path.as_str()).map_err(|_| io_error::Kind::InvalidArgument)
            }
        }
    }

    pub(crate) fn close(&mut self, file_system: &mut littlefs::lfs_t) -> Result<()> {
        convert_result(unsafe { littlefs::lfs_dir_close(file_system, &mut self.directory) })?;

        Ok(())
    }
}

/// The name in `name`, the buffer of a directory entry. `None` if no path can
/// hold it: it is not UTF-8, it is empty or it contains a separator.
///
/// The name comes from storage. LittleFS copies at most the size of the buffer,
/// so a longer name has no terminator.
fn get_entry_name(name: &[c_char]) -> Option<&str> {
    // SAFETY: `c_char` and `u8` have the same size and alignment.
    let bytes = unsafe { core::slice::from_raw_parts(name.as_ptr().cast::<u8>(), name.len()) };
    let name = CStr::from_bytes_until_nul(bytes).ok()?.to_str().ok()?;

    (!name.is_empty() && !name.contains('/')).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_names_that_no_path_can_hold_are_rejected() {
        let name = |bytes: &[u8; 4]| bytes.map(|byte| byte as c_char);

        assert_eq!(get_entry_name(&name(b"abc\0")), Some("abc"));
        // No terminator: the stored name is longer than the buffer.
        assert_eq!(get_entry_name(&name(b"abcd")), None);
        // Not UTF-8.
        assert_eq!(get_entry_name(&name(b"a\xff\0\0")), None);
        assert_eq!(get_entry_name(&name(b"\0\0\0\0")), None);
        assert_eq!(get_entry_name(&name(b"a/b\0")), None);
    }

    #[test]
    fn set_position_rejects_positions_above_32_bits() {
        let device = file_system::MemoryDevice::<512>::new_static(512 * 128);
        let fs = crate::FileSystem::new_format(device, crate::Options::new(256)).unwrap();
        fs.operation(|native| {
            let mut directory = Directory::lookup(native, Path::ROOT)?;

            // A position LittleFS can represent still reaches it: 2 skips the
            // "." and ".." pseudo-entries.
            directory.set_position(native, 2)?;
            assert_eq!(directory.get_position(native)?, 2);

            // Positions above 32 bits are rejected before the call; a
            // truncated position would silently resume at the wrong entry.
            for position in [(u32::MAX as Size) + 1, (1u64 << 32) + 2, (1u64 << 32) + 100] {
                assert_eq!(
                    directory.set_position(native, position),
                    Err(io_error::Kind::FileTooLarge)
                );
            }

            // A rejected position must not move the directory.
            assert_eq!(directory.get_position(native)?, 2);
            directory.close(native)
        })
        .unwrap();
    }
}
