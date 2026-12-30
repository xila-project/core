use core::{
    cell::UnsafeCell,
    marker::PhantomData,
    ops::{Deref, DerefMut},
};

use portable_atomic::{AtomicBool, Ordering};

/// A value that one caller at a time can use. A second caller gets nothing at once.
///
/// Interrupts stay enabled while the value is in use, so it is for work that is too long
/// for a critical section, for example a transfer. A holder can use the value for as long
/// as necessary, also across an `await`.
///
/// The mutex does not wait. A caller can wait in a loop only if no holder keeps the guard
/// across an `await` and the caller cannot interrupt the holder. Otherwise, the holder
/// cannot continue and the loop never ends.
///
/// ```
/// let mutex = shared::TryMutex::new(1);
/// let mut value = mutex.try_lock().unwrap();
/// *value += 1;
/// assert!(mutex.try_lock().is_none());
/// drop(value);
/// assert_eq!(*mutex.try_lock().unwrap(), 2);
/// ```
pub struct TryMutex<T> {
    /// Whether a [`TryMutexGuard`] exists.
    locked: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: a shared mutex gives access to `value` only through the one guard, so it moves
// the value between threads but never shares it. This needs `Send` only.
unsafe impl<T: Send> Sync for TryMutex<T> {}

impl<T> TryMutex<T> {
    /// Creates an unlocked mutex.
    pub const fn new(value: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    /// Returns the value until the guard is dropped, or nothing while another guard exists.
    pub fn try_lock(&self) -> Option<TryMutexGuard<'_, T>> {
        // `Acquire` makes the changes of the previous holder visible.
        if self.locked.swap(true, Ordering::Acquire) {
            return None;
        }
        // Create the guard only after the lock succeeds: its drop unlocks the mutex.
        Some(TryMutexGuard {
            mutex: self,
            value: PhantomData,
        })
    }
}

/// The exclusive use of the value of a [`TryMutex`]. A drop, also during a panic, unlocks
/// the mutex.
///
/// Two threads can share a guard only if they can share the value:
///
/// ```compile_fail,E0277
/// fn share(_: impl Sync) {}
/// share(shared::TryMutex::new(core::cell::Cell::new(0)).try_lock().unwrap());
/// ```
pub struct TryMutexGuard<'a, T> {
    mutex: &'a TryMutex<T>,
    /// Gives the guard the `Send` and `Sync` rules of the reference that it stands for.
    value: PhantomData<&'a mut T>,
}

impl<T> Deref for TryMutexGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: `locked` was clear when this guard was made and stays set until its drop,
        // so no other guard exists. The borrow of the guard excludes a mutable reference.
        unsafe { &*self.mutex.value.get() }
    }
}

impl<T> DerefMut for TryMutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as in `deref`. The mutable borrow of the guard excludes each other reference.
        unsafe { &mut *self.mutex.value.get() }
    }
}

impl<T> Drop for TryMutexGuard<'_, T> {
    fn drop(&mut self) {
        // `Release` makes the changes of this holder visible to the next one.
        self.mutex.locked.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        thread,
    };

    use super::*;

    #[test]
    fn a_failed_attempt_does_not_unlock() {
        let mutex = TryMutex::new(());
        let guard = mutex.try_lock().unwrap();
        for _ in 0..3 {
            assert!(mutex.try_lock().is_none());
        }
        drop(guard);
        assert!(mutex.try_lock().is_some());
        assert!(mutex.try_lock().is_some());
    }

    #[test]
    fn a_panic_of_the_holder_unlocks() {
        let mutex = TryMutex::new(0);
        let result = catch_unwind(AssertUnwindSafe(|| {
            *mutex.try_lock().unwrap() = 1;
            let _guard = mutex.try_lock().unwrap();
            panic!("the holder stops");
        }));
        assert!(result.is_err());
        assert_eq!(*mutex.try_lock().unwrap(), 1);
    }

    #[test]
    fn threads_never_hold_the_value_together() {
        const THREADS: usize = 4;
        const TURNS: usize = if cfg!(miri) { 50 } else { 20_000 };
        // Not atomic: a second holder loses an increment.
        let mutex = TryMutex::new([0; 2]);
        thread::scope(|scope| {
            for _ in 0..THREADS {
                scope.spawn(|| {
                    for _ in 0..TURNS {
                        let mut value = loop {
                            match mutex.try_lock() {
                                Some(value) => break value,
                                None => thread::yield_now(),
                            }
                        };
                        value[0] += 1;
                        value[1] += 1;
                    }
                });
            }
        });
        assert_eq!(*mutex.try_lock().unwrap(), [THREADS * TURNS; 2]);
    }
}
