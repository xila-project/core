use io_error::{Kind, Result};

pub trait MountOperations {
    fn mount(&self) -> Result<()> {
        Ok(())
    }

    fn unmount(&self) -> Result<()> {
        Err(Kind::Unsupported)
    }
}
