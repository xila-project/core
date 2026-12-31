use core::mem::{ManuallyDrop, replace};

use crate::{
    AttributeOperations, Attributes, Context, DirectoryOperations, FileSystemOperations, Flags,
    Path,
};
use io_error::Result;

/// Operations on one entry of an open directory.
///
/// A backend implements them when another program can change its directories, such as a
/// directory of the host. The virtual file system then opens each directory of a path once and
/// never asks the backend to resolve a parent path again after a check.
///
/// A name is a single normal entry name, without separators or dot segments. No operation
/// follows a symbolic link.
pub trait DirectoryEntryOperations: FileSystemOperations {
    /// Open the child directory `name` into `context`.
    fn lookup_directory_entry(
        &self,
        parent: &Context,
        name: &str,
        context: &mut Context,
    ) -> Result<()>;

    /// Open the child file `name` into `context`.
    fn lookup_file_entry(
        &self,
        parent: &Context,
        name: &str,
        context: &mut Context,
        flags: Flags,
    ) -> Result<()>;

    /// See [`FileSystemOperations::create_directory`] for the attributes.
    fn create_directory_entry(
        &self,
        parent: &Context,
        name: &str,
        attributes: &Attributes,
    ) -> Result<()>;

    /// See [`FileSystemOperations::create_file`] for the attributes.
    fn create_file_entry(
        &self,
        parent: &Context,
        name: &str,
        attributes: &Attributes,
    ) -> Result<()>;

    /// See [`FileSystemOperations::save_file`].
    fn save_file_entry(
        &self,
        _parent: &Context,
        _name: &str,
        _attributes: &Attributes,
        _contents: &[u8],
        _exclusive: bool,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    fn remove_entry(&self, parent: &Context, name: &str) -> Result<()>;

    /// Move an entry. Reject a move into the source directory or one of its descendants.
    fn rename_entry(
        &self,
        source_parent: &Context,
        source_name: &str,
        destination_parent: &Context,
        destination_name: &str,
    ) -> Result<()>;

    /// Create `new_name` as a hard link to `existing_name`. See [`FileSystemOperations::link`].
    fn link_entry(
        &self,
        _existing_parent: &Context,
        _existing_name: &str,
        _new_parent: &Context,
        _new_name: &str,
    ) -> Result<()> {
        Err(io_error::Kind::Unsupported)
    }

    /// Create the symbolic link `name` to `target`.
    fn create_symlink_entry(
        &self,
        target: &Path,
        parent: &Context,
        name: &str,
        attributes: &Attributes,
    ) -> Result<()>;

    /// Read the target of the symbolic link `name`.
    fn read_symlink_entry(&self, parent: &Context, name: &str, buffer: &mut [u8]) -> Result<usize>;

    /// See [`FileSystemOperations::get_attributes`].
    fn get_entry_attributes(
        &self,
        parent: &Context,
        name: &str,
        attributes: &mut Attributes,
    ) -> Result<()>;

    /// See [`FileSystemOperations::set_attributes`].
    fn set_entry_attributes(
        &self,
        parent: &Context,
        name: &str,
        attributes: &Attributes,
    ) -> Result<()>;
}

/// The entry operations of a backend. No value exists without the Cargo feature, so the compiler
/// removes the code that uses one.
#[derive(Clone, Copy)]
struct Entries {
    operations: &'static dyn DirectoryEntryOperations,
    #[cfg(not(feature = "directory_entry_operations"))]
    _never: core::convert::Infallible,
}

impl Entries {
    #[cfg(feature = "directory_entry_operations")]
    fn of(file_system: &'static dyn FileSystemOperations) -> Option<Self> {
        let operations = file_system.directory_entry_operations()?;
        Some(Self { operations })
    }

    #[cfg(not(feature = "directory_entry_operations"))]
    fn of(_: &'static dyn FileSystemOperations) -> Option<Self> {
        None
    }
}

/// An open directory of a backend with [`DirectoryEntryOperations`]. The drop closes it.
pub struct OpenDirectory {
    entries: Entries,
    context: Context,
}

impl OpenDirectory {
    /// Return whether the backend uses open directories. It takes paths otherwise.
    pub fn is_supported_by(file_system: &'static dyn FileSystemOperations) -> bool {
        Entries::of(file_system).is_some()
    }

    /// Open the root of a file system, or return nothing if its backend takes paths.
    pub fn open_root(file_system: &'static dyn FileSystemOperations) -> Result<Option<Self>> {
        let Some(entries) = Entries::of(file_system) else {
            return Ok(None);
        };
        let mut context = Context::new_empty();
        file_system.lookup_directory(&mut context, Path::ROOT)?;
        Ok(Some(Self { entries, context }))
    }

    /// Open the directory of `context` again, or return nothing if its backend takes paths.
    pub fn open_again(
        file_system: &'static dyn FileSystemOperations,
        context: &Context,
    ) -> Result<Option<Self>> {
        let Some(entries) = Entries::of(file_system) else {
            return Ok(None);
        };
        let context = file_system.clone_context(context)?;
        Ok(Some(Self { entries, context }))
    }

    pub fn open_child(&self, name: &str) -> Result<Self> {
        let mut context = Context::new_empty();
        self.operations()
            .lookup_directory_entry(&self.context, name, &mut context)?;
        Ok(Self {
            entries: self.entries,
            context,
        })
    }

    pub fn duplicate(&self) -> Result<Self> {
        Ok(Self {
            entries: self.entries,
            context: self.operations().clone_context(&self.context)?,
        })
    }

    pub fn operations(&self) -> &'static dyn DirectoryEntryOperations {
        self.entries.operations
    }

    pub fn context(&self) -> &Context {
        &self.context
    }

    /// Read the attributes of the directory itself.
    pub fn get_attributes(&mut self, attributes: &mut Attributes) -> Result<()> {
        AttributeOperations::get_attributes(self.operations(), &mut self.context, attributes)
    }

    /// Change the attributes of the directory itself.
    pub fn set_attributes(&mut self, attributes: &Attributes) -> Result<()> {
        AttributeOperations::set_attributes(self.operations(), &mut self.context, attributes)
    }

    /// Give the open directory to the caller, which must close it.
    pub fn into_context(self) -> Context {
        let mut directory = ManuallyDrop::new(self);
        replace(&mut directory.context, Context::new_empty())
    }
}

impl Drop for OpenDirectory {
    fn drop(&mut self) {
        let _ = DirectoryOperations::close(self.operations(), &mut self.context);
    }
}
