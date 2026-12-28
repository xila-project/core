use super::littlefs;
use io_error::{Kind, Result};

pub(crate) fn convert_result(error: i32) -> Result<u32> {
    match error {
        littlefs::lfs_error_LFS_ERR_IO => Err(Kind::InputOutput),
        littlefs::lfs_error_LFS_ERR_CORRUPT => Err(Kind::CorruptData),
        littlefs::lfs_error_LFS_ERR_NOENT => Err(Kind::NotFound),
        littlefs::lfs_error_LFS_ERR_EXIST => Err(Kind::AlreadyExists),
        littlefs::lfs_error_LFS_ERR_NOTDIR => Err(Kind::NotADirectory),
        littlefs::lfs_error_LFS_ERR_ISDIR => Err(Kind::IsADirectory),
        littlefs::lfs_error_LFS_ERR_NOTEMPTY => Err(Kind::DirectoryNotEmpty),
        littlefs::lfs_error_LFS_ERR_BADF => Err(Kind::BadDescriptor),
        littlefs::lfs_error_LFS_ERR_FBIG => Err(Kind::FileTooLarge),
        littlefs::lfs_error_LFS_ERR_INVAL => Err(Kind::InvalidArgument),
        littlefs::lfs_error_LFS_ERR_NOSPC => Err(Kind::NoSpace),
        littlefs::lfs_error_LFS_ERR_NOMEM => Err(Kind::OutOfMemory),
        littlefs::lfs_error_LFS_ERR_NOATTR => Err(Kind::MissingAttribute),
        littlefs::lfs_error_LFS_ERR_NAMETOOLONG => Err(Kind::NameTooLong),
        littlefs::lfs_error_LFS_ERR_BUSY => Err(Kind::ResourceBusy),
        _ => {
            if error >= littlefs::lfs_error_LFS_ERR_OK {
                Ok(error as u32)
            } else {
                Err(Kind::InputOutput)
            }
        }
    }
}
