//! LittleFS enumeration constants with one Rust type on every host.
//!
//! bindgen gives each C enumeration constant the enumeration's underlying
//! type, which the C compiler picks per target: `unsigned int` (`u32`) with
//! GCC or Clang on Linux, but `int` (`i32`) on Windows (MSVC). Comparing or
//! combining them directly with the `uint32_t` and `uint8_t` fields of the
//! LittleFS structures therefore compiles on one host and not the other.
//!
//! Every constant below is cast once to the type of the C field or argument
//! it is used with, so the rest of the crate never depends on the type bindgen
//! picked. Use these instead of the raw `lfs_open_flags_*`, `lfs_type_*` and
//! `lfs_whence_flags_*` bindings. (`lfs_error_*` has negative values, so it is
//! `int` on every host and needs no alias.)

#![allow(
    clippy::unnecessary_cast,
    reason = "a cast that changes nothing on one host converts the type on another"
)]

use crate::littlefs;

// `flags` argument of `lfs_file_open` and `lfs_file_opencfg` (`int`).

pub(crate) const OPEN_READ_ONLY: i32 = littlefs::lfs_open_flags_LFS_O_RDONLY as i32;
#[cfg(test)]
pub(crate) const OPEN_WRITE_ONLY: i32 = littlefs::lfs_open_flags_LFS_O_WRONLY as i32;
pub(crate) const OPEN_READ_WRITE: i32 = littlefs::lfs_open_flags_LFS_O_RDWR as i32;
pub(crate) const OPEN_CREATE: i32 = littlefs::lfs_open_flags_LFS_O_CREAT as i32;
pub(crate) const OPEN_EXCLUSIVE: i32 = littlefs::lfs_open_flags_LFS_O_EXCL as i32;
pub(crate) const OPEN_TRUNCATE: i32 = littlefs::lfs_open_flags_LFS_O_TRUNC as i32;
pub(crate) const OPEN_APPEND: i32 = littlefs::lfs_open_flags_LFS_O_APPEND as i32;

// `flags` field of `lfs_file_t` (`uint32_t`).

/// Bits of the access mode (`LFS_O_RDONLY`, `LFS_O_WRONLY` or `LFS_O_RDWR`).
pub(crate) const FILE_ACCESS_MASK: u32 = littlefs::lfs_open_flags_LFS_O_RDWR as u32;
pub(crate) const FILE_READ_ONLY: u32 = littlefs::lfs_open_flags_LFS_O_RDONLY as u32;
/// The file does not match storage because of a write.
pub(crate) const FILE_DIRTY: u32 = littlefs::lfs_open_flags_LFS_F_DIRTY as u32;
/// The file has data written since the last flush. LittleFS sets this, not
/// `LFS_F_DIRTY`, on `lfs_file_write`, so pending state must check both.
pub(crate) const FILE_WRITING: u32 = littlefs::lfs_open_flags_LFS_F_WRITING as u32;
/// The content is in the metadata of the directory and uses no block.
#[cfg(feature = "stepped_block_scan")]
pub(crate) const FILE_INLINE: u32 = littlefs::lfs_open_flags_LFS_F_INLINE as u32;
/// The file has uncommitted data or metadata (`LFS_F_WRITING | LFS_F_DIRTY`):
/// the next sync or close commits it.
pub(crate) const FILE_PENDING: u32 = FILE_DIRTY | FILE_WRITING;
/// The file does not match storage because another open changed it.
pub(crate) const FILE_DUSTY: u32 = littlefs::lfs_open_flags_LFS_F_DUSTY as u32;
/// A write or commit failed. The close of LittleFS then stores nothing, but its
/// synchronization can store a damaged file.
pub(crate) const FILE_ERRORED: u32 = littlefs::lfs_open_flags_LFS_F_ERRED as u32;
/// The file has write access and is from a mount that the driver replaced:
/// its data is lost. LittleFS does not use this bit.
pub(crate) const FILE_DETACHED: u32 = littlefs::lfs_open_flags_LFS_F_DETACHED as u32;
/// The commit changes only attributes, so other opens keep valid contents.
/// `lfs_file_sync` reads this bit. The driver sets it for one call.
pub(crate) const FILE_SAME_DATA: u32 = littlefs::lfs_open_flags_LFS_F_SAME_DATA as u32;
/// The flags that such a file gets. The scan for free blocks does not read
/// the blocks of an inline file: the old mount did not store all of them.
pub(crate) const FILE_LOST: u32 = FILE_DETACHED | littlefs::lfs_open_flags_LFS_F_INLINE as u32;

// `tag` field of `lfs_gstate_t` (`uint32_t`).

/// A rename is pending: `lfs_gstate_hasmove`, which has no binding.
pub(crate) const PENDING_RENAME: u32 = 0x7000_0000;

// `type` field of `lfs_info` and `lfs_mlist` (`uint8_t`).

pub(crate) const TYPE_REGULAR: u8 = littlefs::lfs_type_LFS_TYPE_REG as u8;
pub(crate) const TYPE_DIRECTORY: u8 = littlefs::lfs_type_LFS_TYPE_DIR as u8;

// `whence` argument of `lfs_file_seek` (`int`).

pub(crate) const SEEK_START: i32 = littlefs::lfs_whence_flags_LFS_SEEK_SET as i32;
pub(crate) const SEEK_CURRENT: i32 = littlefs::lfs_whence_flags_LFS_SEEK_CUR as i32;
pub(crate) const SEEK_END: i32 = littlefs::lfs_whence_flags_LFS_SEEK_END as i32;
