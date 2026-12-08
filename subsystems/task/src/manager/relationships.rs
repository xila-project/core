// Relationships module - handles parent/child relationships between tasks

use alloc::vec::Vec;

use super::Manager;
use crate::{Result, TaskIdentifier};

impl Manager {
    /// Number of currently registered tasks, including the root task.
    ///
    /// This is an instantaneous registry count, not a CPU utilization measure.
    /// It does not allocate or traverse task relationships.
    pub fn get_task_count(&self) -> usize {
        self.with(|inner| inner.tasks.len())
    }

    /// Get the children tasks of a task.
    pub fn get_children(&self, task_identifier: TaskIdentifier) -> Result<Vec<TaskIdentifier>> {
        Ok(self.with(|inner| {
            inner
                .tasks
                .iter()
                .filter(|metadata| metadata.parent == task_identifier)
                .map(|metadata| metadata.identifier)
                .collect()
        }))
    }

    /// Get the parent task of a task.
    pub fn get_parent(&self, task_identifier: TaskIdentifier) -> Result<TaskIdentifier> {
        self.with_task(task_identifier, |task| task.parent)
    }
}
