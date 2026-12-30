use alloc::boxed::Box;
use core::ops::{Deref, DerefMut};

use io_error::{Kind, Result};
use shared::{TryMutex, TryMutexGuard};

pub(super) mod traits;

/// The state of a device or a file system until its unmount, for one caller at a time.
///
/// The state is on the heap: a move of the owner does not copy it through the stack, and
/// the unmount returns its memory.
pub struct MountCell<T>(TryMutex<Option<Box<T>>>);

impl<T> MountCell<T> {
    /// Creates a mounted cell.
    pub fn new(value: T) -> Self {
        Self(TryMutex::new(Some(Box::new(value))))
    }

    /// Returns the state until the guard is dropped.
    ///
    /// # Errors
    ///
    /// Returns [`Kind::WouldBlock`] while another caller holds the state, and
    /// [`Kind::DeviceUnavailable`] after the unmount.
    // The inlined checks cost about 540 bytes of flash on a Cortex-M4 board.
    #[inline(never)]
    pub fn try_get(&self) -> Result<MountGuard<'_, T>> {
        let slot = self.0.try_lock().ok_or(Kind::WouldBlock)?;
        if slot.is_none() {
            return Err(Kind::DeviceUnavailable);
        }
        Ok(MountGuard(slot))
    }

    /// Creates the state again after an unmount. A mounted cell keeps its state.
    ///
    /// # Errors
    ///
    /// Returns [`Kind::WouldBlock`] while another caller holds the state.
    pub fn mount(&self, create: impl FnOnce() -> T) -> Result<()> {
        self.0
            .try_lock()
            .ok_or(Kind::WouldBlock)?
            .get_or_insert_with(|| Box::new(create()));
        Ok(())
    }

    /// Drops the state.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Self::try_get`].
    pub fn unmount(&self) -> Result<()> {
        self.try_get().map(MountGuard::unmount)
    }
}

/// The exclusive use of the state of a [`MountCell`].
pub struct MountGuard<'a, T>(TryMutexGuard<'a, Option<Box<T>>>);

impl<T> MountGuard<'_, T> {
    /// Drops the state before it releases the cell.
    pub fn unmount(mut self) {
        *self.0 = None;
    }
}

// The slot is full: `try_get` checks it, and only `unmount`, which takes the guard, clears it.
impl<T> Deref for MountGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.0.as_ref().unwrap()
    }
}

impl<T> DerefMut for MountGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.0.as_mut().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use alloc::rc::Rc;

    use super::*;

    #[test]
    fn one_caller_holds_the_state() {
        let cell = MountCell::new(1);
        let mut state = cell.try_get().unwrap();
        *state += 1;
        assert_eq!(cell.try_get().err(), Some(Kind::WouldBlock));
        assert_eq!(cell.mount(|| 0), Err(Kind::WouldBlock));
        assert_eq!(cell.unmount(), Err(Kind::WouldBlock));
        drop(state);
        assert_eq!(*cell.try_get().unwrap(), 2);
    }

    #[test]
    fn unmount_drops_the_state_until_the_next_mount() {
        let state = Rc::new(1);
        let cell = MountCell::new(state.clone());
        assert_eq!(cell.mount(|| Rc::new(2)), Ok(()));
        assert_eq!(**cell.try_get().unwrap(), 1);
        assert_eq!(cell.unmount(), Ok(()));
        assert_eq!(Rc::strong_count(&state), 1);
        assert_eq!(cell.try_get().err(), Some(Kind::DeviceUnavailable));
        assert_eq!(cell.unmount(), Err(Kind::DeviceUnavailable));
        assert_eq!(cell.mount(|| Rc::new(2)), Ok(()));
        assert_eq!(**cell.try_get().unwrap(), 2);
    }
}
