// Signals module - handles task signal management

use super::Manager;
use crate::{Result, TaskIdentifier, signal::Signal};

impl Manager {
    /// Queue a signal for a task.
    ///
    /// # Errors
    ///
    /// Return [`crate::Error::InvalidTaskIdentifier`] if the task does not exist.
    pub async fn send_signal(&self, task_identifier: TaskIdentifier, signal: Signal) -> Result<()> {
        Self::get_task_mutable(&mut *self.0.write().await, task_identifier)
            .map(|task| task.signals.send(signal))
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
