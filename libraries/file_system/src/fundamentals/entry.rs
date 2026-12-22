//! Directory entry representation for file system operations.

//!
//! This module provides the [`Entry`] structure which represents individual
//! entries within directories, such as files, subdirectories, and other file system objects.

use alloc::string::String;

use crate::{Kind, Path, PathOwned, Time};

use super::{Inode, Size};

/// Represents a single entry within a directory.
///
/// A directory entry contains metadata about a file system object including its
/// inode number, name, type, size, and last modification time. This structure is
/// used when reading directory contents to provide information about each item
/// within the directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The inode number identifying this file system object
    pub inode: Inode,
    /// The name of this directory entry
    pub name: String,
    /// The type of file system object (file, directory, etc.)
    pub kind: Kind,
    /// The size of the file system object in bytes
    pub size: Size,
    /// The last modification time, in UTC seconds since the Unix epoch.
    ///
    /// `0` means unknown: the time was never set (no UTC clock was available)
    /// or the object was created without Xila attributes.
    pub modification: Time,
}

impl Entry {
    /// Create a new directory entry with the specified metadata.
    ///
    /// # Arguments
    ///
    /// * `inode` - Unique inode number for this file system object
    /// * `name` - Name of the file or directory
    /// * `type` - Type of the file system object
    /// * `size` - Size in bytes (for files) or entry count (for directories)
    /// * `modification` - Last modification time of the file system object
    ///
    /// # Examples
    ///
    /// ```rust
    /// # extern crate alloc;
    /// use file_system::{Entry, Inode, Kind, Size, Time};
    /// use alloc::string::String;
    ///
    /// let entry = Entry::new(
    ///     123,
    ///     String::from("example.txt"),
    ///     Kind::File,
    ///     2048,
    ///     Time::new(1_700_000_000),
    /// );
    /// ```
    pub fn new(inode: Inode, name: String, r#type: Kind, size: Size, modification: Time) -> Self {
        Self {
            inode,
            name,
            kind: r#type,
            size,
            modification,
        }
    }

    pub fn join_path(&self, base_path: impl AsRef<Path>) -> Option<PathOwned> {
        base_path.as_ref().join(Path::from_str(&self.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;

    #[test]
    fn test_entry_size() {
        #[cfg(target_pointer_width = "32")]
        assert_eq!(core::mem::size_of::<Entry>(), 40);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(core::mem::size_of::<Entry>(), 56);
    }
}
