// Utilities module - helper functions and common operations

use super::{Inner, Manager, Metadata};
use crate::{Error, Result, TaskIdentifier};
impl Inner {
    /// Return the position of a task, or where to insert it.
    pub(crate) fn position(&self, task: TaskIdentifier) -> core::result::Result<usize, usize> {
        self.tasks
            .binary_search_by_key(&task, |metadata| metadata.identifier)
    }

    /// Return the task that runs in the executor slot at address `internal`.
    pub(crate) fn find_internal(&self, internal: usize) -> Option<&Metadata> {
        self.tasks
            .iter()
            .find(|metadata| metadata.internal_identifier == internal)
    }
}

impl Manager {
    pub(crate) fn get_task(inner: &Inner, task_identifier: TaskIdentifier) -> Result<&Metadata> {
        let index = inner
            .position(task_identifier)
            .map_err(|_| Error::InvalidTaskIdentifier)?;
        Ok(&inner.tasks[index])
    }

    pub(crate) fn get_task_mutable(
        inner: &mut Inner,
        task_identifier: TaskIdentifier,
    ) -> Result<&mut Metadata> {
        let index = inner
            .position(task_identifier)
            .map_err(|_| Error::InvalidTaskIdentifier)?;
        Ok(&mut inner.tasks[index])
    }

    /// Run `function` on the metadata of a task inside the critical section.
    pub(crate) fn with_task<R>(
        &self,
        task_identifier: TaskIdentifier,
        function: impl FnOnce(&mut Metadata) -> R,
    ) -> Result<R> {
        self.with(|inner| Self::get_task_mutable(inner, task_identifier).map(function))
    }
}
