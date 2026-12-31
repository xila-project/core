use super::utilities::MAX_PATH_LENGTH;
use alloc::vec::Vec;
use file_system::{
    AccessFlags, AttributeFlags, Attributes, BaseOperations, Context, DirectoryEntryOperations,
    FileSystemOperations, Flags, OpenDirectory, Path, SynchronousOperations,
};
use io_error::Result;

/// One entry of a mount.
///
/// Each operation uses the name of the entry in the open parent directory, or the path if the
/// backend takes paths. Only this type chooses between the two.
#[derive(Clone, Copy)]
pub(super) struct Entry<'a> {
    pub(super) file_system: &'static dyn FileSystemOperations,
    pub(super) parent: &'a Option<OpenDirectory>,
    /// The path on the mount.
    pub(super) path: &'a Path,
}

impl<'a> Entry<'a> {
    /// The operations, the open parent directory and the name, if the parent is open.
    fn in_parent(
        &self,
    ) -> Result<Option<(&'static dyn DirectoryEntryOperations, &'a Context, &'a str)>> {
        let Some(parent) = self.parent else {
            return Ok(None);
        };
        let name = self
            .path
            .get_file_name()
            .ok_or(io_error::Kind::InvalidPath)?;
        Ok(Some((parent.operations(), parent.context(), name)))
    }

    pub(super) fn get_attributes(&self, attributes: &mut Attributes) -> Result<()> {
        match self.in_parent()? {
            Some((entries, parent, name)) => entries.get_entry_attributes(parent, name, attributes),
            None => FileSystemOperations::get_attributes(self.file_system, self.path, attributes),
        }
    }

    pub(super) fn set_attributes(&self, attributes: &Attributes) -> Result<()> {
        match self.in_parent()? {
            Some((entries, parent, name)) => entries.set_entry_attributes(parent, name, attributes),
            None => FileSystemOperations::set_attributes(self.file_system, self.path, attributes),
        }
    }

    pub(super) fn create_file(&self, attributes: &Attributes) -> Result<()> {
        match self.in_parent()? {
            Some((entries, parent, name)) => entries.create_file_entry(parent, name, attributes),
            None => self.file_system.create_file(self.path, attributes),
        }
    }

    pub(super) fn save_file(
        &self,
        attributes: &Attributes,
        contents: &[u8],
        exclusive: bool,
    ) -> Result<()> {
        match self.in_parent()? {
            Some((entries, parent, name)) => {
                entries.save_file_entry(parent, name, attributes, contents, exclusive)
            }
            None => self
                .file_system
                .save_file(self.path, attributes, contents, exclusive),
        }
    }

    pub(super) fn create_directory(&self, attributes: &Attributes) -> Result<()> {
        match self.in_parent()? {
            Some((entries, parent, name)) => {
                entries.create_directory_entry(parent, name, attributes)
            }
            None => self.file_system.create_directory(self.path, attributes),
        }
    }

    pub(super) fn create_symlink(&self, target: &Path, attributes: &Attributes) -> Result<()> {
        match self.in_parent()? {
            Some((entries, parent, name)) => {
                entries.create_symlink_entry(target, parent, name, attributes)
            }
            None => self
                .file_system
                .create_symlink(target, self.path, attributes),
        }
    }

    pub(super) fn open_file(&self, context: &mut Context, flags: Flags) -> Result<()> {
        match self.in_parent()? {
            Some((entries, parent, name)) => {
                entries.lookup_file_entry(parent, name, context, flags)
            }
            None => self.file_system.lookup_file(context, self.path, flags),
        }
    }

    pub(super) fn open_directory(&self, context: &mut Context) -> Result<()> {
        match self.in_parent()? {
            Some((entries, parent, name)) => entries.lookup_directory_entry(parent, name, context),
            None => self.file_system.lookup_directory(context, self.path),
        }
    }

    pub(super) fn remove(&self) -> Result<()> {
        match self.in_parent()? {
            Some((entries, parent, name)) => entries.remove_entry(parent, name),
            None => self.file_system.remove(self.path),
        }
    }

    /// Move the entry to `new`, which is on the same mount.
    pub(super) fn rename(&self, new: &Entry<'_>) -> Result<()> {
        match (self.in_parent()?, new.in_parent()?) {
            (Some((entries, parent, name)), Some((_, new_parent, new_name))) => {
                entries.rename_entry(parent, name, new_parent, new_name)
            }
            _ => self.file_system.rename(self.path, new.path),
        }
    }

    /// Create the hard link `new`, which is on the same mount.
    pub(super) fn link(&self, new: &Entry<'_>) -> Result<()> {
        match (self.in_parent()?, new.in_parent()?) {
            (Some((entries, parent, name)), Some((_, new_parent, new_name))) => {
                entries.link_entry(parent, name, new_parent, new_name)
            }
            _ => self.file_system.link(self.path, new.path),
        }
    }

    /// Read the target of a link, which has `size` bytes.
    ///
    /// A persisted link is a file with the target. Only a backend with native links has an
    /// operation to read them.
    pub(super) fn read_symlink(&self, buffer: &mut [u8], size: usize) -> Result<usize> {
        let read = match self.in_parent()? {
            Some((entries, parent, name)) => entries.read_symlink_entry(parent, name, buffer),
            None => self.file_system.read_symlink(self.path, buffer),
        };
        if read != Err(io_error::Kind::Unsupported) {
            return read;
        }
        let mut context = Context::new_empty();
        self.open_file(&mut context, AccessFlags::Read.into())?;
        let read = self
            .file_system
            .read_sync(&mut context, &mut buffer[..size], 0);
        let close = BaseOperations::close(self.file_system, &mut context);
        let read = read?;
        close?;
        if read != size {
            return Err(io_error::Kind::CorruptData);
        }
        Ok(read)
    }

    /// Replace the content of `buffer` by the target of the link.
    pub(super) fn read_link_payload(&self, buffer: &mut Vec<u8>) -> Result<()> {
        let mut attributes = Attributes::new().set_mask(AttributeFlags::Size);
        self.get_attributes(&mut attributes)?;
        let size = *attributes.get_size().ok_or(io_error::Kind::InputOutput)? as usize;
        if size == 0 || size > MAX_PATH_LENGTH {
            return Err(io_error::Kind::CorruptData);
        }
        buffer.resize(size, 0);
        if self.read_symlink(buffer, size)? != size {
            return Err(io_error::Kind::CorruptData);
        }
        Ok(())
    }
}
