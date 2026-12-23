//! Terminal interrupts for one command and its explicit pipeline stages.

use super::{Inner, Manager, Metadata, TaskAuthority, signals::wake};
use crate::{Error, Result, signal::Signal};
use core::task::Context;

/// A terminal selection. Both generations must still exist at delivery.
#[derive(Clone, Copy)]
pub struct ForegroundTask {
    manager: &'static Manager,
    caller: u64,
    target: u64,
}

impl TaskAuthority<'_> {
    /// The nonzero registration number for SET_FOREGROUND_TASK.
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

impl Inner {
    fn registration(&self, generation: u64) -> Result<&Metadata> {
        self.tasks
            .iter()
            .find(|task| task.generation == generation)
            .ok_or(Error::InvalidTaskIdentifier)
    }

    fn follows<'a>(&'a self, mut task: &'a Metadata, target: &Metadata) -> bool {
        while task.generation != target.generation {
            if !task.follow_interrupts {
                return false;
            }
            let Ok(parent) = Manager::get_task(self, task.parent) else {
                return false;
            };
            task = parent;
        }
        true
    }
}

impl Manager {
    /// Check the caller of a terminal control against the live registration.
    pub fn foreground_task(
        &'static self,
        context: &Context<'_>,
        generation: u64,
    ) -> Result<ForegroundTask> {
        let waker = context.waker();
        if !core::ptr::eq(waker.vtable(), super::lifecycle::embassy_vtable()) {
            return Err(Error::ThreadNotRegistered);
        }
        self.with(|inner| {
            let caller = inner
                .find_internal(waker.data() as usize)
                .ok_or(Error::ThreadNotRegistered)?;
            caller.check_signal(inner.registration(generation)?)?;
            Ok(ForegroundTask {
                manager: self,
                caller: caller.generation,
                target: generation,
            })
        })
    }

    /// Let this task receive its parent's terminal interrupts until it exits.
    /// Only a pipeline stage or a command that the shell waits for opts in.
    pub async fn follow_parent_interrupts(&self) -> Result<()> {
        let internal = Self::get_current_internal_identifier().await?;
        self.with(|inner| {
            let task = inner
                .find_internal(internal)
                .ok_or(Error::ThreadNotRegistered)?;
            let identifier = task.identifier;
            if identifier == task.parent {
                return Err(Error::OperationNotPermitted);
            }
            let interrupted = Self::get_task(inner, task.parent)?
                .signals
                .has_signal(Signal::Interrupt);
            let task = Self::get_task_mutable(inner, identifier)?;
            task.follow_interrupts = true;
            if interrupted {
                task.signals.send(Signal::Interrupt);
            }
            Ok(())
        })
    }

    /// Consume only the keyboard interrupt. Leave shutdown requests pending.
    pub fn take_interrupt(&self, task: crate::TaskIdentifier) -> Result<bool> {
        self.with_task(task, |task| {
            let pending = task.signals.has_signal(Signal::Interrupt);
            task.signals.clear(Signal::Interrupt);
            pending
        })
    }
}

impl ForegroundTask {
    /// Deliver in task context. Never wake the executor under the table lock.
    pub fn interrupt(self) -> Result<()> {
        let mut cursor = 0;
        loop {
            let next = self.manager.with(|inner| {
                let target = inner.registration(self.target)?;
                inner.registration(self.caller)?.check_signal(target)?;
                let start = inner
                    .tasks
                    .partition_point(|task| usize::from(task.identifier) < cursor);
                let Some(index) = inner.tasks[start..].iter().position(|task| {
                    task.generation == self.target
                        || (self.caller == self.target && inner.follows(task, target))
                }) else {
                    return Ok(None);
                };
                let task = &mut inner.tasks[start + index];
                task.signals.send(Signal::Interrupt);
                Ok(Some((task.identifier, task.internal_identifier)))
            })?;
            let Some((identifier, internal)) = next else {
                return Ok(());
            };
            // A task identifier has half the width of usize.
            cursor = usize::from(identifier) + 1;
            wake(internal);
        }
    }
}
