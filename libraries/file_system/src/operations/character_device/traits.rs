use crate::{BaseOperations, DirectBaseOperations, MountOperations};

/// Start of the program name of a verified package or of a service of the system.
/// The identifier follows it. Other programs have the name of their file, which has
/// no `/`.
pub const PACKAGE_NAME_PREFIX: &str = "package/";

pub trait CharacterDevice: BaseOperations + MountOperations {
    /// Open the device for a program. The virtual file system calls this function
    /// instead of [`BaseOperations::open`].
    ///
    /// `user` is the user of the task that opens the device. `program` returns the
    /// name of its package after [`PACKAGE_NAME_PREFIX`], or else the name of its
    /// file. The user can choose the name of a file, so do not trust a name without
    /// the prefix. `program` allocates, so a device calls it only if it uses the name.
    #[cfg(feature = "device_opener")]
    fn open_for(
        &self,
        context: &mut crate::Context,
        _user: users::UserIdentifier,
        _program: &dyn Fn() -> io_error::Result<alloc::string::String>,
    ) -> io_error::Result<()> {
        self.open(context)
    }

    /// Snapshot device readiness without consuming data. Return `None` to use
    /// the VFS fallback, which reports the requested read/write directions
    /// allowed by the opening's access mode. I/O on such devices may still suspend.
    ///
    /// `context` has the shared data of the opening ([`crate::Context::new_shared`]). It is
    /// empty when the opening keeps private data, because another task can use the file during
    /// the probe. The probe can run after [`BaseOperations::close`], and it must then return
    /// without an access to a released resource.
    ///
    /// Drivers overriding this with a precise probe must call
    /// [`crate::readiness::notify_readiness`] after changes that can wake a poller.
    fn readiness(
        &self,
        _context: &crate::Context,
        _interests: crate::ReadyEvents,
    ) -> io_error::Result<Option<crate::ReadyEvents>> {
        Ok(None)
    }
}

pub trait DirectCharacterDevice: DirectBaseOperations + MountOperations {
    /// See [`CharacterDevice::readiness`] for the default and notification contract.
    /// The context of a direct device is always empty.
    fn readiness(
        &self,
        _context: &crate::Context,
        _interests: crate::ReadyEvents,
    ) -> io_error::Result<Option<crate::ReadyEvents>> {
        Ok(None)
    }
}

impl<T: DirectCharacterDevice> CharacterDevice for T {
    fn readiness(
        &self,
        context: &crate::Context,
        interests: crate::ReadyEvents,
    ) -> io_error::Result<Option<crate::ReadyEvents>> {
        DirectCharacterDevice::readiness(self, context, interests)
    }
}
