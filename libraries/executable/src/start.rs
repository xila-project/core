//! The state that a new task needs to start its program.

use alloc::{boxed::Box, string::String, vec::Vec};
use task::{EnvironmentVariable, TaskIdentifier};
use users::UserIdentifier;

use crate::{ExecutableContext, Identity, MainFuture, Result, Standard};

/// The function in a [`MainFunction`](crate::MainFunction).
type Main =
    Box<dyn Fn(&'static ExecutableContext, Standard<'static>, Vec<String>) -> MainFuture + 'static>;

/// What the task of a program needs before the program runs.
///
/// It is in a heap block of its own, which is free when the program starts. The task keeps
/// its spawn closure and the future of its body as long as the program runs, so a value in
/// one of them, such as the 272 bytes of the standard streams, stays allocated until then.
pub(crate) struct Start {
    pub(crate) context: &'static ExecutableContext,
    pub(crate) main: Main,
    pub(crate) standard: Standard<'static>,
    pub(crate) inputs: Vec<String>,
    pub(crate) identity: Option<Identity>,
    pub(crate) new_user: Option<UserIdentifier>,
    pub(crate) environment: Option<Vec<EnvironmentVariable>>,
    #[cfg(feature = "terminal_interrupt")]
    pub(crate) follow_interrupts: bool,
}

/// A [`Start`] in a heap block. An array of one item, because a vector is the only
/// allocation in stable Rust that can report a failure, and it converts to this type.
pub(crate) type StartBlock = Box<[Start; 1]>;

impl Start {
    /// Move the state into its heap block.
    ///
    /// # Errors
    ///
    /// Return [`io_error::Kind::OutOfMemory`] if there is no memory for the block.
    pub(crate) fn into_block(self) -> Result<StartBlock> {
        let mut block = Vec::new();
        block
            .try_reserve_exact(1)
            .map_err(|_| io_error::Kind::OutOfMemory)?;
        block.push(self);
        block
            .try_into()
            .map_err(|_| io_error::Kind::OutOfMemory.into())
    }
}

/// Start the program on its own task, and return its exit status.
pub(crate) async fn run(mut start: StartBlock, task: TaskIdentifier) -> isize {
    let [state] = &mut *start;
    let task_manager = state.context.task_manager;
    // The identity is set before the program starts, on its own task only.
    // The task was registered a moment ago, so this cannot fail; if it ever
    // did, the program must not run with an identity it was not given.
    // The task and its descendants are marked as running with a granted
    // identity (`task::Manager::is_identity_granted`).
    if let Some(identity) = state.identity
        && task_manager
            .grant_identity(task, identity.user, identity.group)
            .is_err()
    {
        return -1;
    }
    if let Some(new_user) = state.new_user {
        task_manager.set_user(task, new_user).unwrap();
    }
    if let Some(environment) = state.environment.take() {
        // The task was registered a moment ago, so replacement cannot fail.
        let _ = task_manager.replace_environment_variables(task, environment);
    }

    #[cfg(feature = "terminal_interrupt")]
    if state.follow_interrupts && task_manager.follow_parent_interrupts().await.is_err() {
        return -1;
    }
    match call_main(start).await {
        Ok(_) => 0,
        Err(error) => -(error.get() as isize),
    }
}

/// Free the block, then create the future of the program.
///
/// Not inlined: the copy of the streams on the stack ends before the program runs.
#[inline(never)]
fn call_main(start: StartBlock) -> MainFuture {
    let Start {
        context,
        main,
        standard,
        inputs,
        ..
    } = unbox(start);
    main(context, standard, inputs)
}

/// Move the state out and free its block. A move out of a box alone keeps the block until
/// the box leaves its scope.
fn unbox(block: StartBlock) -> Start {
    let [state] = *block;
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size_of_future<F>(_: impl FnOnce(StartBlock, TaskIdentifier) -> F) -> usize {
        size_of::<F>()
    }

    /// The task keeps this future as long as the program runs.
    #[test]
    fn the_task_does_not_keep_the_start_state() {
        let size = size_of_future(run);
        assert!(size <= 128, "{size} bytes");
        assert!(size_of::<Start>() > size);
    }
}
