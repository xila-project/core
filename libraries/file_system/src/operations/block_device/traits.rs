use super::{ERASE, EraseRange, GET_BLOCK_COUNT, GET_BLOCK_SIZE};
use crate::{
    BaseOperations, ControlCommand, DirectBaseOperations, DirectSynchronousOperations,
    MountOperations, Size,
};
use io_error::Result;
use shared::AnyByLayout;

pub trait BlockDevice: BaseOperations + MountOperations {}

pub trait DirectBlockDevice: DirectBaseOperations + MountOperations {
    fn get_block_size(&self) -> Result<u32> {
        let mut block_size: u32 = 0;

        self.control_sync(
            GET_BLOCK_SIZE::IDENTIFIER,
            AnyByLayout::NONE,
            AnyByLayout::from_mutable(&mut block_size),
        )?;
        Ok(block_size)
    }

    fn get_block_count(&self) -> Result<Size> {
        let mut total_size: Size = 0;

        self.control_sync(
            GET_BLOCK_COUNT::IDENTIFIER,
            AnyByLayout::NONE,
            AnyByLayout::from_mutable(&mut total_size),
        )?;
        Ok(total_size)
    }

    /// Prepare a byte range for writing, as raw flash requires before programming.
    ///
    /// The range reads back unspecified data afterwards, and any write to it then
    /// succeeds. Devices that can rewrite in place need not implement `ERASE`:
    /// callers treat [`io_error::Kind::Unsupported`] as "nothing to do".
    fn erase(&self, position: Size, size: Size) -> Result<()> {
        self.control_sync(
            ERASE::IDENTIFIER,
            AnyByLayout::from(&EraseRange { position, size }),
            AnyByLayout::NONE,
        )
    }
}

impl<T> BlockDevice for T where T: DirectBlockDevice + MountOperations {}
