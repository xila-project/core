use crate::{BaseOperations, DirectBaseOperations, MountOperations};

pub trait CharacterDevice: BaseOperations + MountOperations {
    /// Snapshot device readiness without consuming data. Return `None` to use
    /// the VFS fallback, which reports the requested read/write directions
    /// allowed by the opening's access mode. I/O on such devices may still suspend.
    ///
    /// Drivers overriding this with a precise probe must call
    /// [`crate::readiness::notify_readiness`] after changes that can wake a poller.
    fn readiness(
        &self,
        _interests: crate::ReadyEvents,
    ) -> io_error::Result<Option<crate::ReadyEvents>> {
        Ok(None)
    }
}

pub trait DirectCharacterDevice: DirectBaseOperations + MountOperations {
    /// See [`CharacterDevice::readiness`] for the default and notification contract.
    fn readiness(
        &self,
        _interests: crate::ReadyEvents,
    ) -> io_error::Result<Option<crate::ReadyEvents>> {
        Ok(None)
    }
}

impl<T: DirectCharacterDevice> CharacterDevice for T {
    fn readiness(
        &self,
        interests: crate::ReadyEvents,
    ) -> io_error::Result<Option<crate::ReadyEvents>> {
        DirectCharacterDevice::readiness(self, interests)
    }
}
