// Properties module - handles task properties like user, group, and environment variables

use super::Manager;
use crate::{EnvironmentVariable, Error, Result, TaskIdentifier};
use alloc::{string::String, vec::Vec};
use users::{GroupIdentifier, UserIdentifier};

/// Remove the variables called `name`. One non-generic copy serves set, remove and
/// replace.
fn remove_named(variables: &mut Vec<EnvironmentVariable>, name: &str) {
    variables.retain(|variable| variable.get_name() != name);
}

impl Manager {
    /// Set the user of a task.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if the task does not exist.
    pub fn set_user(&self, task_identifier: TaskIdentifier, user: UserIdentifier) -> Result<()> {
        self.with_task(task_identifier, |task| task.user = user)
    }

    /// Set the group of a task.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if the task does not exist.
    pub fn set_group(&self, task_identifier: TaskIdentifier, group: GroupIdentifier) -> Result<()> {
        self.with_task(task_identifier, |task| task.group = group)
    }

    /// Give `task_identifier` the identity `user` and `group` on behalf of the
    /// program that launched it, instead of the one it inherited.
    ///
    /// The task, and every task it spawns from then on, is marked as running
    /// with a granted identity (see [`Self::is_identity_granted`]). The mark is
    /// set together with the identity, under one lock, and nothing clears it:
    /// neither a later identity change nor the exit of an ancestor, so a
    /// descendant keeps it even once it has been reparented to the root task.
    ///
    /// The identity of a packaged service sets no mark: it has fewer rights than
    /// the supervisor that grants it, so untrusted code can run with it (decision
    /// record 0410). A mark that is already there stays.
    ///
    /// The mark holds against untrusted code, which cannot spawn tasks. Trusted
    /// native code can still spawn a task with an unmarked parent of its choice,
    /// just as it can change any task's identity.
    pub fn grant_identity(
        &self,
        task_identifier: TaskIdentifier,
        user: UserIdentifier,
        group: GroupIdentifier,
    ) -> Result<()> {
        self.with_task(task_identifier, |metadata| {
            metadata.user = user;
            metadata.group = group;
            metadata.identity_granted |= !user.is_service();
        })
    }

    /// Whether `task_identifier`, or one of its ancestors, was given its
    /// identity by its launcher through [`Self::grant_identity`]. Runtimes for
    /// untrusted code use it to refuse running with an identity that another
    /// program granted.
    pub fn is_identity_granted(&self, task_identifier: TaskIdentifier) -> Result<bool> {
        self.with_task(task_identifier, |task| task.identity_granted)
    }

    /// Set an environment variable of a task. A variable with the same name is replaced.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if the task does not exist.
    ///
    /// # Panics
    ///
    /// Panic if `name` or `value` contains a NUL byte.
    pub fn set_environment_variable(
        &self,
        task_identifier: TaskIdentifier,
        name: &str,
        value: &str,
    ) -> Result<()> {
        let environment_variable = EnvironmentVariable::new(name, value);

        // The removed variable drops inside the critical section. It is a
        // shared string of this crate, so its drop code does not call back.
        self.with_task(task_identifier, |metadata| {
            // A variable of the same name is replaced.
            remove_named(&mut metadata.environment_variables, name);
            metadata.environment_variables.push(environment_variable);
        })
    }

    /// Append environment variables to a task.
    ///
    /// The function does not remove existing variables of the same names.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if the task does not exist.
    ///
    /// # Panics
    ///
    /// Panic if a name or a value contains a NUL byte.
    pub fn set_environment_variables(
        &self,
        task_identifier: TaskIdentifier,
        environment_variables: &[(&str, &str)],
    ) -> Result<()> {
        // Allocate the variables before the critical section.
        let variables: Vec<EnvironmentVariable> = environment_variables
            .iter()
            .map(|(name, value)| EnvironmentVariable::new(name, value))
            .collect();
        self.with_task(task_identifier, |metadata| {
            for variable in variables {
                remove_named(&mut metadata.environment_variables, variable.get_name());
                metadata.environment_variables.push(variable);
            }
        })
    }

    /// Replace the whole environment of a task with `variables`, as one atomic
    /// update. A later entry overrides an earlier one of the same name. A spawned
    /// task starts with a copy of its parent's environment; this gives it an
    /// explicit one instead.
    pub fn replace_environment_variables(
        &self,
        task_identifier: TaskIdentifier,
        variables: Vec<EnvironmentVariable>,
    ) -> Result<()> {
        // Deduplicate before taking the lock, so the lock covers no allocation
        // beyond the replaced list's release.
        let mut replacement: Vec<EnvironmentVariable> = Vec::with_capacity(variables.len());
        for variable in variables {
            remove_named(&mut replacement, variable.get_name());
            replacement.push(variable);
        }
        let previous = self.with_task(task_identifier, |task| {
            core::mem::replace(&mut task.environment_variables, replacement)
        })?;
        drop(previous);

        Ok(())
    }

    /// Set the system value of the variable `name` to `value`.
    ///
    /// The root task gets `value`, and so does every task that still follows
    /// the system value: a task whose `name` equals the root task's previous
    /// value, or that has no `name` when the root task had none. A task that
    /// set a value of its own keeps it. Tasks spawned later inherit `value`
    /// from their parent, as every variable is inherited.
    ///
    /// All updated tasks share one string, and the update holds one lock, so
    /// no task sees a mix of the old and the new value. A task that set its
    /// own value equal to the previous system value cannot be told apart from
    /// one that inherited it, so it follows the change too.
    pub fn set_system_environment_variable(&self, name: &str, value: &str) {
        let variable = EnvironmentVariable::new(name, value);

        self.with(|inner| Self::set_system_environment_variable_inner(inner, name, &variable));
    }

    fn set_system_environment_variable_inner(
        inner: &mut super::Inner,
        name: &str,
        variable: &EnvironmentVariable,
    ) {
        let previous = Self::get_task(inner, Self::ROOT_TASK_IDENTIFIER)
            .ok()
            .and_then(|root| {
                root.environment_variables
                    .iter()
                    .find(|variable| variable.get_name() == name)
            })
            .cloned();
        let previous = previous.as_ref().map(EnvironmentVariable::get_value);

        for metadata in inner.tasks.iter_mut() {
            let current = metadata
                .environment_variables
                .iter()
                .find(|variable| variable.get_name() == name)
                .map(EnvironmentVariable::get_value);
            if metadata.identifier != Self::ROOT_TASK_IDENTIFIER && current != previous {
                continue;
            }
            remove_named(&mut metadata.environment_variables, name);
            metadata.environment_variables.push(variable.clone());
        }
    }

    /// Remove the environment variables of a task with this name. Nothing happens if the task has
    /// no such variable.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if the task does not exist.
    pub fn remove_environment_variable(
        &self,
        task_identifier: TaskIdentifier,
        name: &str,
    ) -> Result<()> {
        self.with_task(task_identifier, |task| {
            remove_named(&mut task.environment_variables, name)
        })
    }

    /// Get user identifier of the owner of a task.
    pub fn get_user(&self, task_identifier: TaskIdentifier) -> Result<UserIdentifier> {
        self.with_task(task_identifier, |task| task.user)
    }

    /// Check that a task runs as root.
    ///
    /// An operation that changes a protected state in memory or in raw flash
    /// calls this function first. See decision 0460.
    ///
    /// # Errors
    ///
    /// Return `OperationNotPermitted` for another user, or
    /// `InvalidTaskIdentifier` if the task does not exist.
    pub fn require_root(&self, task: TaskIdentifier) -> Result<()> {
        if self.get_user(task)? == UserIdentifier::ROOT {
            Ok(())
        } else {
            Err(Error::OperationNotPermitted)
        }
    }

    /// Get group identifier of the owner of a task.
    pub fn get_group(&self, task_identifier: TaskIdentifier) -> Result<GroupIdentifier> {
        self.with_task(task_identifier, |task| task.group)
    }

    /// Return the first environment variable of a task with this name.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if the task does not exist. Return
    /// [`Error::InvalidEnvironmentVariable`] if it has no such variable.
    pub fn get_environment_variable(
        &self,
        task_identifier: TaskIdentifier,
        name: &str,
    ) -> Result<EnvironmentVariable> {
        self.with_task(task_identifier, |task| {
            task.environment_variables
                .iter()
                .find(|variable| variable.get_name() == name)
                .cloned()
        })?
        // If the variable is not found, return an error
        .ok_or(Error::InvalidEnvironmentVariable)
    }

    /// Get one environment entry by its current index, sharing its string.
    pub fn get_environment_variable_at(
        &self,
        task_identifier: TaskIdentifier,
        index: usize,
    ) -> Result<Option<EnvironmentVariable>> {
        self.with_task(task_identifier, |task| {
            task.environment_variables.get(index).cloned()
        })
    }

    /// Return a copy of the environment of a task.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if the task does not exist.
    pub fn get_environment_variables(
        &self,
        task_identifier: TaskIdentifier,
    ) -> Result<Vec<EnvironmentVariable>> {
        self.with_task(task_identifier, |task| task.environment_variables.clone())
    }

    /// # Arguments
    /// * `Task_identifier` - The identifier of the task.
    pub fn get_name(&self, task_identifier: TaskIdentifier) -> Result<String> {
        self.with_task(task_identifier, |task| task.name.clone())
    }

    /// Replace the name of a task. A runtime that runs the program of a package uses
    /// it after it verified the package. The name is then
    /// `file_system::PACKAGE_NAME_PREFIX` and the package identifier.
    ///
    /// A device can use this name to identify the program that opens it. Do not take
    /// the name from data of the program, and use the prefix only for a verified
    /// package.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if the task does not exist.
    pub fn set_name(&self, task_identifier: TaskIdentifier, name: String) -> Result<()> {
        // Free the old name after the critical section.
        self.with_task(task_identifier, |task| {
            core::mem::replace(&mut task.name, name)
        })
        .map(drop)
    }
}
