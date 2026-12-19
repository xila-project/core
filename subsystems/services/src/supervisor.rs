//! The supervisor task: it starts the services and restarts them by policy.

use crate::{
    DIRECTORY, MAXIMUM_RESTARTS, MAXIMUM_SERVICES, Restart, STABLE_RUN_TIME, STANDARD_ERROR,
    STANDARD_INPUT, STANDARD_OUTPUT, Service, TIME_UNIT,
};
use alloc::{boxed::Box, vec::Vec};
use core::{pin::pin, task::Poll, time::Duration};
use executable::{ExecutableContext, Launch, Standard};
use file_system::{Kind, Path};
use task::{JoinHandle, Manager, TaskIdentifier, signal::Signal};
use virtual_file_system::{Directory, VirtualFileSystem};

/// Spawn the supervisor as a child task of `parent`, with [`TIME_UNIT`].
///
/// Call it one time, after the root file system is mounted. Do not put the
/// supervisor in the `services` list of `lifecycle::Supervisor`: the shutdown
/// pipeline must stop the services before it commits storage.
pub async fn start(
    context: &'static ExecutableContext,
    parent: TaskIdentifier,
) -> task::Result<JoinHandle<()>> {
    let (handle, _) = context
        .task_manager
        .spawn(parent, "Services", None, async move |task| {
            run(context, task, TIME_UNIT).await
        })
        .await?;
    Ok(handle)
}

/// Read the service files and supervise the services from `task`, the current
/// task, until no service can start again.
///
/// `unit` is the time unit of the back-off and of [`STABLE_RUN_TIME`]. After a
/// lifecycle request or a termination signal to `task`, the supervisor starts
/// nothing and returns when the running services ended.
pub async fn run(context: &'static ExecutableContext, task: TaskIdentifier, unit: Duration) {
    // The futures of `load` and `Entry::start` are large. They are on the heap
    // only while they run, so the resident future of the task stays small.
    let mut entries = Box::pin(load(context.virtual_file_system, task)).await;
    let unit_milliseconds = milliseconds(unit).max(1);
    let now = || (milliseconds(context.time_manager.monotonic_now()) / unit_milliseconds) as u32;

    loop {
        let mut next_start: Option<u32> = None;
        let mut active = false;
        for entry in &mut entries {
            if let State::Waiting = entry.state {
                if is_stopping(context, task) {
                    entry.state = State::Stopped;
                } else if now() >= entry.time {
                    Box::pin(entry.start(context, task, now())).await;
                }
            }
            match entry.state {
                State::Running(_) => active = true,
                State::Waiting => {
                    active = true;
                    next_start = Some(next_start.map_or(entry.time, |time| time.min(entry.time)));
                }
                State::Stopped => {}
            }
        }
        if !active {
            return;
        }

        // Wait for a service to end, for the next start time or, if the
        // supervisor is not stopping yet, for a signal. `send_signal` wakes the
        // task.
        let stopping = is_stopping(context, task);
        if stopping && next_start.is_some() {
            // A stop arrived during a start: stop the waiting entries now.
            continue;
        }
        let delay = next_start.map(|time| unit * time.saturating_sub(now()));
        let mut back_off = pin!(async move {
            match delay {
                Some(delay) => Manager::sleep(delay).await,
                None => core::future::pending().await,
            }
        });
        core::future::poll_fn(|poll_context| {
            let mut ended = false;
            for entry in entries.iter_mut() {
                if let State::Running(handle) = &mut entry.state
                    && let Poll::Ready(status) = handle.poll_join(poll_context)
                {
                    entry.end(status, now());
                    ended = true;
                }
            }
            if ended
                || (!stopping && is_stopping(context, task))
                || back_off.as_mut().poll(poll_context).is_ready()
            {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
    }
}

/// Whether the system or the supervisor task was asked to stop.
fn is_stopping(context: &ExecutableContext, task: TaskIdentifier) -> bool {
    !lifecycle::SYSTEM.is_running()
        || matches!(
            context.task_manager.peek_signal(task),
            Ok(Some(Signal::Termination | Signal::Interrupt))
        )
}

fn milliseconds(duration: Duration) -> u64 {
    duration.as_secs() * 1000 + u64::from(duration.subsec_millis())
}

enum State {
    Running(JoinHandle<isize>),
    /// Waiting for its start time.
    Waiting,
    /// Ended, and not started again until the next boot.
    Stopped,
}

struct Entry {
    service: Service,
    state: State,
    /// In time units: the start time while the service runs, the time of the
    /// next start while it waits.
    time: u32,
    /// The number of consecutive restarts.
    restarts: u8,
}

// The supervisor holds one entry for each service: keep it small on the
// 32-bit targets.
#[cfg(target_pointer_width = "32")]
const _: () = assert!(core::mem::size_of::<Entry>() <= 44);

impl Entry {
    async fn start(&mut self, context: &'static ExecutableContext, task: TaskIdentifier, now: u32) {
        self.time = now;
        match launch(context, task, &self.service).await {
            Ok(handle) => self.state = State::Running(handle),
            Err(error) => {
                log::error!(
                    "Services: {} did not start: {error}",
                    self.service.executable
                );
                self.end(-1, now);
            }
        }
    }

    fn end(&mut self, status: isize, now: u32) {
        let run_time = now.saturating_sub(self.time);
        match next_restart(self.service.restart, status, self.restarts, run_time) {
            Some(restarts) => {
                self.restarts = restarts;
                self.time = now.saturating_add(1 << (restarts - 1));
                self.state = State::Waiting;
            }
            None => {
                self.state = State::Stopped;
                log::warning!(
                    "Services: {} ended with status {status} and stays stopped",
                    self.service.executable
                );
            }
        }
    }
}

/// The number of consecutive restarts once a service ended with `status`
/// after `run_time` units, or `None` when it must not start again.
fn next_restart(restart: Restart, status: isize, restarts: u8, run_time: u32) -> Option<u8> {
    let wanted = match restart {
        Restart::Never => false,
        Restart::OnFailure => status != 0,
        Restart::Always => true,
    };
    let restarts = if run_time >= STABLE_RUN_TIME {
        0
    } else {
        restarts
    };
    (wanted && restarts < MAXIMUM_RESTARTS).then_some(restarts + 1)
}

/// Read the service files, in directory order. A file that is not valid is
/// logged and ignored.
async fn load(virtual_file_system: &VirtualFileSystem, task: TaskIdentifier) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut directory = match Directory::open(virtual_file_system, task, DIRECTORY).await {
        Ok(directory) => directory,
        Err(io_error::Kind::NotFound) => return entries,
        Err(error) => {
            log::error!("Services: {} is not readable: {error}", DIRECTORY.as_str());
            return entries;
        }
    };
    loop {
        let item = match directory.read().await {
            Ok(Some(item)) => item,
            Ok(None) => break,
            Err(error) => {
                log::error!("Services: {} is not readable: {error}", DIRECTORY.as_str());
                break;
            }
        };
        if !item.name.ends_with(".json") {
            continue;
        }
        let Some(path) = DIRECTORY.append(&item.name) else {
            continue;
        };
        if item.kind != Kind::File {
            log::error!("Services: {path} is ignored: it is a {}", item.kind);
            continue;
        }
        if entries.len() == MAXIMUM_SERVICES {
            log::warning!("Services: {path} is ignored: more than {MAXIMUM_SERVICES} services");
            break;
        }
        match Service::read(virtual_file_system, task, &path).await {
            Ok(service) => entries.push(Entry {
                service,
                state: State::Waiting,
                time: 0,
                restarts: 0,
            }),
            Err(error) => log::error!("Services: {path} is ignored: {error}"),
        }
    }
    let _ = directory.close(virtual_file_system).await;
    entries
}

/// Start one service. `execute_with` resolves the path again, so the program
/// and its directories must be written by root only and must not be symbolic
/// links: then no other user can replace the program after this check.
async fn launch(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    service: &Service,
) -> executable::Result<JoinHandle<isize>> {
    let virtual_file_system = context.virtual_file_system;
    let text = service.executable.as_str();
    // "/", then each directory of the path, then the program.
    let ends = text
        .match_indices('/')
        .map(|(index, _)| index.max(1))
        .chain(core::iter::once(text.len()));
    for end in ends {
        let statistics = virtual_file_system
            .get_link_statistics_for_task(task, &Path::new(&text[..end]))
            .await?;
        if statistics.kind == Kind::SymbolicLink || !statistics.is_written_by_root_only() {
            return Err(executable::Error::PermissionDenied);
        }
    }
    let path = Path::new(text);
    let standard = Standard::open(
        &STANDARD_INPUT,
        &STANDARD_OUTPUT,
        &STANDARD_ERROR,
        task,
        virtual_file_system,
        context,
    )
    .await?;
    executable::execute_with(
        context,
        path,
        service.arguments.clone(),
        standard,
        None,
        Launch::default().with_network(service.network),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_policy_decides_bounded_restarts() {
        assert_eq!(next_restart(Restart::Never, 1, 0, 0), None);
        assert_eq!(next_restart(Restart::OnFailure, 0, 0, 0), None);
        assert_eq!(next_restart(Restart::OnFailure, -1, 0, 0), Some(1));
        assert_eq!(next_restart(Restart::Always, 0, 2, 0), Some(3));
        let (maximum, stable) = (MAXIMUM_RESTARTS, STABLE_RUN_TIME);
        assert_eq!(next_restart(Restart::Always, 0, maximum, stable - 1), None);
        assert_eq!(next_restart(Restart::Always, 0, maximum, stable), Some(1));
    }
}
