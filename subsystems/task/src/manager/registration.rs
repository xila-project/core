// Registration module - handles task registration and basic task data

use super::{Inner, Manager, Metadata};
use crate::{Error, Result, TaskIdentifier, signal::SignalAccumulator, task::TaskIdentifierInner};
use alloc::{string::String, vec::Vec};
use users::{GroupIdentifier, UserIdentifier};

impl Manager {
    #[cfg(test)]
    pub(crate) fn register(&self, parent: TaskIdentifier, name: &str) -> Result<TaskIdentifier> {
        let name = String::from(name);
        self.with(|inner| {
            Self::register_inner(inner, parent, name).map(|(identifier, _)| identifier)
        })
    }

    /// Add a task to the table and return its identifier and insertion index.
    /// The caller allocates `name` before it takes the lock.
    pub(super) fn register_inner(
        inner: &mut Inner,
        parent: TaskIdentifier,
        name: String,
    ) -> Result<(TaskIdentifier, usize)> {
        if inner.tasks.len() >= inner.maximum_tasks {
            return Err(Error::TooManyTasks);
        }
        // - Get parent task information if any (inheritance)
        let (parent_task_identifier, parent_environment_variables, user, group, identity_granted) =
            if inner.tasks.is_empty() {
                if inner.root_established || parent != Self::ROOT_TASK_IDENTIFIER {
                    return Err(Error::InvalidTaskIdentifier);
                }
                (
                    Manager::ROOT_TASK_IDENTIFIER, // Root task is its own parent
                    Vec::new(),
                    UserIdentifier::ROOT,
                    GroupIdentifier::ROOT,
                    false,
                )
            } else if let Ok(metadata) = Self::get_task(inner, parent) {
                (
                    parent,
                    metadata.environment_variables.clone(),
                    metadata.user,
                    metadata.group,
                    metadata.identity_granted,
                )
            } else {
                return Err(Error::InvalidTaskIdentifier);
            };

        let generation = inner
            .next_generation
            .checked_add(1)
            .ok_or(Error::TooManyTasks)?;
        inner.next_generation = generation;
        let mut candidate = TaskIdentifierInner::from(inner.root_established);
        let mut index = 0;
        for metadata in &inner.tasks {
            let used = metadata.identifier.into_inner();
            if used < candidate {
                index += 1;
                continue;
            }
            if used > candidate {
                break;
            }
            candidate = candidate.checked_add(1).ok_or(Error::TooManyTasks)?;
            index += 1;
        }
        let identifier = TaskIdentifier::new(candidate);

        let metadata = Metadata {
            identifier,
            generation,
            internal_identifier: 0, // Will be set later
            name,
            parent: parent_task_identifier,
            user,
            group,
            identity_granted,
            #[cfg(feature = "terminal_interrupt")]
            follow_interrupts: false,
            environment_variables: parent_environment_variables,
            signals: SignalAccumulator::new(),
            spawner_identifier: usize::MAX, // No spawner until enqueued
            #[cfg(feature = "metrics")]
            instrumentation: None,
            #[cfg(feature = "metrics")]
            runtime_memory: None,
        };

        // Numeric zero remains reserved after root exit. The search above
        // stops at the first entry above `candidate`, so `index` keeps the
        // table sorted.
        inner.tasks.insert(index, metadata);

        inner.root_established = true;
        Ok((identifier, index))
    }

    /// Unregister task.
    ///
    /// If the task has children tasks, the root task adopts them.
    ///
    /// The caller drops the returned metadata after the critical section.
    pub(crate) fn unregister(&self, identifier: TaskIdentifier) -> Result<Metadata> {
        self.with(|inner| {
            let index = inner
                .position(identifier)
                .map_err(|_| Error::InvalidTaskIdentifier)?;

            // Root task adopts all children of the task
            for task in &mut inner.tasks {
                if task.parent == identifier {
                    task.parent = Self::ROOT_TASK_IDENTIFIER;
                    #[cfg(feature = "terminal_interrupt")]
                    {
                        task.follow_interrupts = false;
                    }
                }
            }

            let metadata = inner.tasks.remove(index);
            // Only a task enqueued on a spawner holds a reservation. Adopted
            // and test-registered tasks keep `usize::MAX`.
            if metadata.spawner_identifier != usize::MAX {
                self.release_spawner(metadata.spawner_identifier);
            }
            Ok(metadata)
        })
    }
}
