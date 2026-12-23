// Signals module - handles task signal management

use super::Manager;
use crate::{Result, TaskIdentifier, signal::Signal};

impl Manager {
    /// Queue a signal for a task and wake the task, so that a task that waits
    /// for something else can check its signals without a periodic poll.
    ///
    /// Use this entry point for trusted kernel operations such as shutdown.
    /// User-facing operations use the checked signal method on a task handle.
    ///
    /// # Errors
    ///
    /// Return [`crate::Error::InvalidTaskIdentifier`] if the task does not exist.
    pub fn send_signal(&self, task_identifier: TaskIdentifier, signal: Signal) -> Result<()> {
        let internal = self.with_task(task_identifier, |task| {
            task.signals.send(signal);
            task.internal_identifier
        })?;
        wake(internal);
        Ok(())
    }

    /// Return whether the task has a pending stop signal without consuming it.
    pub fn termination_requested(&self, task: TaskIdentifier) -> bool {
        self.with_task(task, |task| {
            task.signals.has_signal(Signal::Interrupt)
                || task.signals.has_signal(Signal::Termination)
                || task.signals.has_signal(Signal::Kill)
        })
        .unwrap_or(false)
    }

    /// Remove the next signal of a task from its queue and return it. Return `None` if the queue is
    /// empty.
    ///
    /// # Errors
    ///
    /// Return [`crate::Error::InvalidTaskIdentifier`] if the task does not exist.
    pub fn pop_signal(&self, task_identifier: TaskIdentifier) -> Result<Option<Signal>> {
        self.with_task(task_identifier, |task| task.signals.pop())
    }

    /// Return the next signal of a task without removing it. Return `None` if the queue is empty.
    ///
    /// # Errors
    ///
    /// Return [`crate::Error::InvalidTaskIdentifier`] if the task does not exist.
    pub fn peek_signal(&self, task_identifier: TaskIdentifier) -> Result<Option<Signal>> {
        self.with_task(task_identifier, |task| task.signals.peek())
    }
}

/// Wake the Embassy task whose waker data is `internal`.
///
/// The internal identifier of a task is the data of its Embassy waker (see
/// `Manager::get_current_internal_identifier`), and the storage of an Embassy
/// task is never freed. A wake-up of a task that has exited or that is already
/// queued does nothing. A task with no recorded identifier, or a manager that
/// has not polled an Embassy task yet, is not woken.
pub(super) fn wake(internal: usize) {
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

#[cfg(feature = "process_control")]
const STOP_GRACE_PERIOD: core::time::Duration = core::time::Duration::from_secs(1);

/// The result of a cooperative stop request.
#[cfg(feature = "process_control")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopOutcome {
    /// The task left the registry during the grace period.
    Exited,
    /// The task was still registered when the manager queued Kill.
    KillRequested,
}

#[cfg(feature = "process_control")]
impl super::Metadata {
    pub(super) fn check_signal(&self, target: &Self) -> Result<()> {
        if self.user != users::UserIdentifier::ROOT && self.user != target.user {
            return Err(crate::Error::OperationNotPermitted);
        }
        Ok(())
    }
}

#[cfg(feature = "process_control")]
impl super::TaskAuthority<'_> {
    /// Queue a signal from the current task. Check the caller and target under
    /// the task table lock before changing the pending signals.
    ///
    /// # Errors
    ///
    /// Return `ThreadNotRegistered` for an unregistered caller,
    /// `InvalidTaskIdentifier` after the target exits, or
    /// `OperationNotPermitted` if the caller is neither root nor the owner.
    pub async fn send_signal(&self, signal: Signal) -> Result<()> {
        let caller = Manager::get_current_internal_identifier().await?;
        let internal = self.manager.with(|inner| {
            let caller = inner
                .find_internal(caller)
                .ok_or(crate::Error::ThreadNotRegistered)?;
            let target = self.validate(inner)?;
            caller.check_signal(target)?;
            let target = Manager::get_task_mutable(inner, self.task)?;
            target.signals.send(signal);
            Ok(target.internal_identifier)
        })?;
        wake(internal);
        Ok(())
    }

    /// Request termination. If the task is still registered after one second,
    /// queue Kill. Both signals require cooperation from the target.
    pub async fn stop(&self) -> Result<StopOutcome> {
        use crate::Error;
        self.send_signal(Signal::Termination).await?;
        Manager::sleep(STOP_GRACE_PERIOD).await;
        match self.send_signal(Signal::Kill).await {
            Ok(()) => Ok(StopOutcome::KillRequested),
            Err(Error::InvalidTaskIdentifier) => Ok(StopOutcome::Exited),
            Err(error) => Err(error),
        }
    }
}
