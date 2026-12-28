use crate::metadata::{VOLUME_STATISTICS_FIRST_SIZE, validate_output, write_output};
use crate::{Directory, File, Status, VolumeStatistics, XILA_RIGHT_READ, suspend_on_cancellable};
use core::{ffi::c_char, mem::size_of};

/// Check the declared size of the output, read the values and store them.
/// # Safety
/// A non-null output must be aligned, initialized with size and writable for it.
unsafe fn store(
    output: *mut VolumeStatistics,
    read: impl FnOnce() -> Result<file_system::VolumeStatistics, Status>,
) -> Status {
    // SAFETY: the caller initialized the size of a non-null output.
    if let Err(error) = unsafe { validate_output(output, VOLUME_STATISTICS_FIRST_SIZE) } {
        return error;
    }
    match read() {
        Ok(value) => {
            let value = VolumeStatistics {
                size: size_of::<VolumeStatistics>() as u32,
                block_size: value.block_size,
                block_count: value.block_count,
                free_block_count: value.free_block_count,
            };
            // SAFETY: the output is valid, and the caller guarantees its declared size.
            unsafe { write_output(output, &value) };
            Status::Ok
        }
        Err(error) => error,
    }
}

/// Read the size and the free space of the volume that holds an open file. The access
/// mode of the file does not matter. A device or a pipe returns Unsupported.
/// # Safety
/// File must be live and exclusively accessed. Output must be aligned, writable
/// for its declared size, initialized with size, and disjoint from the file.
pub(crate) unsafe extern "C" fn xila_file_get_volume_statistics(
    file: *mut File,
    output: *mut VolumeStatistics,
) -> Status {
    if file.is_null() {
        return Status::InvalidArgument;
    }
    // SAFETY: checked non-null above; the caller guarantees the object is live.
    let file = unsafe { &mut *file };
    // SAFETY: the caller guarantees the output.
    unsafe {
        store(output, || {
            Ok(suspend_on_cancellable(file.inner.get_volume_statistics())?)
        })
    }
}

/// Read the size and the free space of the volume that holds a relative path; an empty
/// path means the capability itself. The directory needs the READ right.
/// # Safety
/// Directory must be live; path readable for length. Output must be aligned,
/// writable for its declared size, initialized with size and disjoint from inputs.
/// Calls must be serialized.
pub(crate) unsafe extern "C" fn xila_directory_get_volume_statistics(
    directory: *const Directory,
    path: *const c_char,
    length: usize,
    output: *mut VolumeStatistics,
) -> Status {
    if directory.is_null() {
        return Status::InvalidArgument;
    }
    // SAFETY: checked non-null above; the caller guarantees the object is live.
    let directory = unsafe { &*directory };
    // SAFETY: the caller guarantees the output and readable path bytes for length.
    unsafe {
        store(output, || {
            let path = directory.relative_path(path, length, XILA_RIGHT_READ, false)?;
            Ok(suspend_on_cancellable(
                directory.root.get_volume_statistics(directory.task, path),
            )?)
        })
    }
}
