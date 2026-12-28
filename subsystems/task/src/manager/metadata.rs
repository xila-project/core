// Metadata module - handles task metadata and data structures

use super::{Inner, Manager};
use crate::{EnvironmentVariable, Error, Result, TaskIdentifier, signal::SignalAccumulator};
use alloc::{string::String, vec::Vec};
use users::{GroupIdentifier, UserIdentifier};

/// Internal representation of a task.
pub(crate) struct Metadata {
    /// Identifier of the task, the sort key of the task table.
    pub(crate) identifier: TaskIdentifier,
    pub(crate) generation: u64,
    /// Internal identifier of the task.
    pub(crate) internal_identifier: usize,
    /// Name of the task.
    pub(crate) name: String,
    /// The children of the task.
    pub(crate) parent: TaskIdentifier,
    /// The identifier of the user that owns the task.
    pub(crate) user: UserIdentifier,
    /// The identifier of the group that owns the task.
    pub(crate) group: GroupIdentifier,
    /// Whether the task, or one of its ancestors, was given its identity by
    /// its launcher (see [`Manager::grant_identity`]). Copied into every task
    /// it spawns afterwards and never cleared.
    pub(crate) identity_granted: bool,
    #[cfg(feature = "terminal_interrupt")]
    pub(super) follow_interrupts: bool,
    /// Environment variables of the task.
    pub(crate) environment_variables: Vec<EnvironmentVariable>,
    /// Signals
    pub(crate) signals: SignalAccumulator,
    /// Index of the spawner that spawned this task (for tracking completion)
    pub(crate) spawner_identifier: usize,
    /// Poll counters of the task's storage slot and its executor; `None` for
    /// adopted tasks.
    #[cfg(feature = "metrics")]
    pub(crate) instrumentation: Option<crate::metrics::TaskInstrumentation>,
    /// Memory owned by one runtime on behalf of this task, if any.
    #[cfg(feature = "metrics")]
    pub(crate) runtime_memory: Option<crate::metrics::RuntimeMemory>,
}

/// Authority bound to one task registration in one manager. Copies retain that
/// registration; they never inherit the identity of a reused numeric task ID.
#[derive(Clone, Copy)]
pub struct TaskAuthority<'a> {
    pub(super) manager: &'a Manager,
    pub(super) task: TaskIdentifier,
    pub(super) generation: u64,
}

impl TaskAuthority<'_> {
    /// The nonzero number of this registration. No other task of the manager
    /// gets it, also not a later task with the same identifier.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn validate<'a>(&self, inner: &'a Inner) -> Result<&'a Metadata> {
        let metadata = Manager::get_task(inner, self.task)?;
        if metadata.generation != self.generation {
            return Err(Error::InvalidTaskIdentifier);
        }
        Ok(metadata)
    }

    /// Read current credentials; exit or ID reuse revokes the authority.
    pub fn user(&self) -> Result<UserIdentifier> {
        self.manager
            .with(|inner| self.validate(inner).map(|metadata| metadata.user))
    }
}

impl Manager {
    /// Return the authority of a task registration.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if no task has this identifier.
    pub fn authority(&self, task: TaskIdentifier) -> Result<TaskAuthority<'_>> {
        let generation =
            self.with(|inner| Self::get_task(inner, task).map(|task| task.generation))?;
        Ok(TaskAuthority {
            manager: self,
            task,
            generation,
        })
    }
}

#[cfg(feature = "process_control")]
impl TaskAuthority<'_> {
    /// Return the numeric identifier of this registration.
    pub fn identifier(&self) -> TaskIdentifier {
        self.task
    }

    /// Copy the owner and name of this registration under one lock.
    pub fn owner_and_name(&self) -> Result<(UserIdentifier, String)> {
        self.manager.with(|inner| {
            let metadata = self.validate(inner)?;
            Ok((metadata.user, metadata.name.clone()))
        })
    }
}

#[cfg(feature = "process_control")]
impl Manager {
    /// Return the next registered task in numeric identifier order.
    /// Pass `None` to start at the first task. A returned handle remains
    /// bound to the same registration after the numeric identifier is reused.
    pub fn next_task(&self, after: Option<TaskIdentifier>) -> Option<TaskAuthority<'_>> {
        self.with(|inner| {
            let index = after.map_or(0, |identifier| {
                inner
                    .tasks
                    .partition_point(|task| task.identifier <= identifier)
            });
            let task = inner.tasks.get(index)?;
            Some(TaskAuthority {
                manager: self,
                task: task.identifier,
                generation: task.generation,
            })
        })
    }
}
