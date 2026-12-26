use crate::{Directory, File, Status, XILA_RIGHT_READ};
use core::{ffi::c_char, mem::size_of};

pub const XILA_STATISTICS_NO_FOLLOW: u32 = 1;
pub const XILA_KIND_FILE: u32 = 1;
pub const XILA_KIND_DIRECTORY: u32 = 2;
pub const XILA_KIND_BLOCK_DEVICE: u32 = 3;
pub const XILA_KIND_CHARACTER_DEVICE: u32 = 4;
pub const XILA_KIND_PIPE: u32 = 5;
pub const XILA_KIND_SOCKET: u32 = 6;
pub const XILA_KIND_SYMLINK: u32 = 7;

/// Versioned output: initialize size to sizeof(XilaStatistics) before each call.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Statistics {
    pub size: u32,
    pub kind: u32,
    pub permissions: u32,
    pub owner_user: u32,
    pub owner_group: u32,
    /// The mount that has the entry, or 0 for an entry on no mount, such as a pipe. Two
    /// entries are the same only when the mount and the inode are equal.
    pub mount: u32,
    pub file_size: u64,
    pub link_count: u64,
    pub inode: u64,
    pub access_nanoseconds: i64,
    pub modification_nanoseconds: i64,
    pub status_change_nanoseconds: i64,
}

/// Size and free space of a volume at the time of the call.
///
/// The free space is an estimate: another program can write immediately after the call,
/// and metadata takes space too. Handle XILA_STATUS_NO_SPACE from each write.
/// Versioned output: initialize size to sizeof(XilaVolumeStatistics) before each call.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VolumeStatistics {
    pub size: u32,
    /// Size of one block in bytes.
    pub block_size: u32,
    pub block_count: u64,
    pub free_block_count: u64,
}

/// Map the internal kind to its published value; never rely on enum order.
pub(crate) const fn kind_value(kind: file_system::Kind) -> u32 {
    use file_system::Kind;
    match kind {
        Kind::File => XILA_KIND_FILE,
        Kind::Directory => XILA_KIND_DIRECTORY,
        Kind::BlockDevice => XILA_KIND_BLOCK_DEVICE,
        Kind::CharacterDevice => XILA_KIND_CHARACTER_DEVICE,
        Kind::Pipe => XILA_KIND_PIPE,
        Kind::Socket => XILA_KIND_SOCKET,
        Kind::SymbolicLink => XILA_KIND_SYMLINK,
    }
}

impl TryFrom<file_system::Statistics> for Statistics {
    type Error = Status;
    fn try_from(value: file_system::Statistics) -> Result<Self, Status> {
        let nanos = |time: file_system::Time| {
            time.as_u64()
                .checked_mul(1_000_000_000)
                .and_then(|n| i64::try_from(n).ok())
                .ok_or(Status::Overflow)
        };
        Ok(Self {
            size: size_of::<Self>() as u32,
            kind: kind_value(value.kind),
            permissions: u32::from(value.permissions.as_u16()),
            owner_user: u32::from(value.user.as_u16()),
            owner_group: u32::from(value.group.as_u16()),
            mount: u32::from(value.mount),
            file_size: value.size,
            link_count: value.links,
            inode: value.inode,
            access_nanoseconds: nanos(value.access)?,
            modification_nanoseconds: nanos(value.modification)?,
            status_change_nanoseconds: nanos(value.status)?,
        })
    }
}

/// Sizes of the first versions. They never change: later fields are appended.
pub(crate) const STATISTICS_FIRST_SIZE: u32 = 72;
#[cfg(feature = "volume_statistics")]
pub(crate) const VOLUME_STATISTICS_FIRST_SIZE: u32 = 24;

/// Check that a versioned output holds at least the first version of its structure.
/// # Safety
/// A non-null output must be aligned and start with its initialized `u32` size.
pub(crate) unsafe fn validate_output<T>(output: *mut T, first_size: u32) -> Result<(), Status> {
    // Read only the size: the caller can have a shorter version of the structure.
    if output.is_null() || unsafe { output.cast::<u32>().read() } < first_size {
        return Err(Status::InvalidArgument);
    }
    Ok(())
}

/// Write the part of `value` that the declared size of the output holds. Padding of the
/// type has no defined value in the output.
/// # Safety
/// `validate_output` accepted the output, which must be writable for its declared size.
pub(crate) unsafe fn write_output<T>(output: *mut T, value: &T) {
    let length = (unsafe { output.cast::<u32>().read() } as usize).min(size_of::<T>());
    // SAFETY: the length is inside both structures, and a copy permits padding.
    unsafe {
        core::ptr::copy_nonoverlapping(
            core::ptr::from_ref(value).cast::<u8>(),
            output.cast::<u8>(),
            length,
        );
    }
}

/// Read metadata of an opened readable file.
/// # Safety
/// File must be live and exclusively accessed. Output must be aligned, writable
/// for its declared size, initialized with size, and disjoint from the file.
pub unsafe extern "C" fn xila_file_get_statistics(
    file: *mut File,
    output: *mut Statistics,
) -> Status {
    if file.is_null() {
        return Status::InvalidArgument;
    }
    // SAFETY: checked non-null above; the caller guarantees the object is live.
    let file = unsafe { &mut *file };
    let result = (|| {
        unsafe {
            validate_output(output, STATISTICS_FIRST_SIZE)?;
        }
        // Metadata is not file content: like POSIX fstat, any open file may be queried.
        Statistics::try_from(file.inner.as_synchronous_file_mut().get_statistics()?)
    })();
    match result {
        Ok(value) => {
            unsafe {
                write_output(output, &value);
            }
            Status::Ok
        }
        Err(error) => error,
    }
}

/// Read relative path metadata; an empty path means the capability itself.
/// # Safety
/// Directory must be live; path readable for length. Output must be aligned,
/// writable for its declared size, initialized with size and disjoint from inputs.
/// Calls must be serialized.
pub unsafe extern "C" fn xila_directory_get_statistics(
    directory: *const Directory,
    path: *const c_char,
    length: usize,
    flags: u32,
    output: *mut Statistics,
) -> Status {
    if directory.is_null() || flags & !XILA_STATISTICS_NO_FOLLOW != 0 {
        return Status::InvalidArgument;
    }
    // SAFETY: checked non-null above; the caller guarantees the object is live.
    let directory = unsafe { &*directory };
    let result = (|| {
        unsafe {
            validate_output(output, STATISTICS_FIRST_SIZE)?;
        }
        // SAFETY: The caller supplies readable path bytes for length.
        let path = unsafe { directory.relative_path(path, length, XILA_RIGHT_READ, false)? };
        let value = crate::suspend_on_cancellable(directory.root.get_statistics(
            directory.task,
            path,
            flags & XILA_STATISTICS_NO_FOLLOW == 0,
        ))?;
        Statistics::try_from(value)
    })();
    match result {
        Ok(value) => {
            unsafe {
                write_output(output, &value);
            }
            Status::Ok
        }
        Err(error) => error,
    }
}
