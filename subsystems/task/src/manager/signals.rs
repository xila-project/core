// Signals module - handles task signal management

use super::Manager;
use crate::{Result, TaskIdentifier, signal::Signal};

impl Manager {
    /// Queue a signal for a task and wake the task, so that a task that waits
    /// for something else can check its signals without a periodic poll.
    ///
    /// # Errors
    ///
    /// Return [`crate::Error::InvalidTaskIdentifier`] if the task does not exist.
    pub async fn send_signal(&self, task_identifier: TaskIdentifier, signal: Signal) -> Result<()> {
        let internal =
            Self::get_task_mutable(&mut *self.0.write().await, task_identifier).map(|task| {
                task.signals.send(signal);
                task.internal_identifier
            })?;
        wake(internal);
        Ok(())
    }

    /// Remove the next signal of a task from its queue and return it. Return `None` if the queue is
    /// empty.
    ///
    /// # Errors
    ///
    /// Return [`crate::Error::InvalidTaskIdentifier`] if the task does not exist.
    pub async fn pop_signal(&self, task_identifier: TaskIdentifier) -> Result<Option<Signal>> {
        Self::get_task_mutable(&mut *self.0.write().await, task_identifier)
            .map(|task| task.signals.pop())
    }

    /// Return the next signal of a task without removing it. Return `None` if the queue is empty.
    ///
    /// # Errors
    ///
    /// Return [`crate::Error::InvalidTaskIdentifier`] if the task does not exist.
    pub async fn peek_signal(&self, task_identifier: TaskIdentifier) -> Result<Option<Signal>> {
        Self::get_task(&*self.0.read().await, task_identifier).map(|task| task.signals.peek())
    }
}

/// Wake the Embassy task whose waker data is `internal`.
///
/// The internal identifier of a task is the data of its Embassy waker (see
/// `Manager::get_current_internal_identifier`), and the storage of an Embassy
/// task is never freed. A wake-up of a task that has exited or that is already
/// queued does nothing. A task with no recorded identifier, or a manager that
/// has not polled an Embassy task yet, is not woken.
fn wake(internal: usize) {
    let vtable = super::lifecycle::embassy_vtable();
    if internal == 0 || vtable.is_null() {
        return;
    }
    // SAFETY: the vtable is the one Embassy gave to a task poll, and the data
    // is the address of a task storage that Embassy keeps for the whole
    // program. Embassy wakers own no resource, so this waker needs no drop
    // beyond the vtable's own.
    let waker = unsafe {
        core::task::Waker::from_raw(core::task::RawWaker::new(internal as *const (), &*vtable))
    };
    waker.wake();
}
