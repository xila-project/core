//! Cooperative task stop with a monotonic deadline, using only the public task
//! manager API (relationships, signals and sleep).
//!
//! Tasks receive [`Signal::Termination`] and must finish by themselves. Embassy
//! cannot preempt or kill a task, so an unresponsive task is reported as
//! [`Error::Timeout`] and keeps every resource it references: nothing is
//! deallocated underneath it.

use crate::Error;
use alloc::vec::Vec;
use core::time::Duration;
use task::{Manager, TaskIdentifier, signal::Signal};

/// Interval between liveness checks while waiting for tasks to finish.
pub const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Ask every descendant of `root` to terminate, except the subtrees rooted at
/// `keep` (runtime services stopped by the driver stage), and wait until they
/// are gone or `budget` elapsed on the monotonic clock `now`.
///
/// Tasks are tracked once discovered, so children that outlive their parent
/// (and therefore lose their place under `root`) are still waited for. Signals
/// go to the most recently discovered (deepest) tasks first and are resent on
/// every check; delivery is idempotent. A new task can get the identifier of a
/// task that ended, `root` included. It has another generation, so it gets no
/// signal and its children do not count.
pub async fn stop(
    manager: &Manager,
    root: TaskIdentifier,
    keep: &[TaskIdentifier],
    now: impl Fn() -> Duration,
    budget: Duration,
) -> Result<(), Error> {
    let deadline = now().saturating_add(budget);
    let root_generation = generation(manager, root);
    let mut tracked: Vec<(TaskIdentifier, u64)> = Vec::new();
    loop {
        // Forget the ended tasks first: `discover` reads the children of the others.
        tracked.retain(|&(task, number)| generation(manager, task) == Some(number));
        let live_root = (generation(manager, root) == root_generation).then_some(root);
        discover(manager, live_root, keep, &mut tracked);
        if tracked.is_empty() {
            return Ok(());
        }

        for &(task, _) in tracked.iter().rev() {
            let _ = manager.send_signal(task, Signal::Termination);
        }

        if now() >= deadline {
            return Err(Error::Timeout);
        }
        Manager::sleep(POLL_INTERVAL).await;
    }
}

/// The registration number of a task, which no later task gets.
fn generation(manager: &Manager, task: TaskIdentifier) -> Option<u64> {
    Some(manager.authority(task).ok()?.generation())
}

fn discover(
    manager: &Manager,
    root: Option<TaskIdentifier>,
    keep: &[TaskIdentifier],
    tracked: &mut Vec<(TaskIdentifier, u64)>,
) {
    let mut index = 0;
    let mut parent = root;
    loop {
        let children = parent.and_then(|parent| manager.get_children(parent).ok());
        for child in children.into_iter().flatten() {
            if Some(child) == root || keep.contains(&child) {
                continue;
            }
            if let Some(number) = generation(manager, child)
                && !tracked.contains(&(child, number))
            {
                tracked.push((child, number));
            }
        }
        let Some(&(next, _)) = tracked.get(index) else {
            return;
        };
        parent = Some(next);
        index += 1;
    }
}

/// Whether the current task was asked to stop.
///
/// Signals are not consumed. Tasks without a signal wakeup must poll this at a
/// bounded interval while blocked.
pub async fn termination_requested(manager: &Manager, task: TaskIdentifier) -> bool {
    manager.termination_requested(task)
}

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit tests use std atomics"
)]
mod tests {
    extern crate std;

    use super::*;
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::Instant,
    };

    fn clock() -> impl Fn() -> Duration {
        let start = Instant::now();
        move || start.elapsed()
    }

    #[task::test]
    async fn cooperative_tasks_stop_and_unresponsive_ones_time_out() {
        static RELEASED: AtomicBool = AtomicBool::new(false);
        static STOP_STUBBORN: AtomicBool = AtomicBool::new(false);
        let manager = task::test_manager();
        let root = manager.get_current_task_identifier().await;
        let spawner = manager.get_spawner(root).unwrap();

        let (service, service_identifier) = manager
            .spawn(root, "Service", Some(spawner), async |_| {
                while !STOP_STUBBORN.load(Ordering::Acquire) {
                    Manager::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();

        let (cooperative, _) = manager
            .spawn(root, "Guest", Some(spawner), async move |task| {
                let manager = task::test_manager();
                // A nested child is stopped too.
                let (child, _) = manager
                    .spawn(task, "Guest child", Some(spawner), async |task| {
                        let manager = task::test_manager();
                        while !termination_requested(manager, task).await {
                            Manager::sleep(Duration::from_millis(5)).await;
                        }
                    })
                    .await
                    .unwrap();
                while !termination_requested(manager, task).await {
                    Manager::sleep(Duration::from_millis(5)).await;
                }
                child.join().await;
                // Cleanup hook: handles are released before the task ends.
                RELEASED.store(true, Ordering::Release);
            })
            .await
            .unwrap();

        assert_eq!(
            stop(
                manager,
                root,
                &[service_identifier],
                clock(),
                Duration::from_secs(2)
            )
            .await,
            Ok(())
        );
        cooperative.join().await;
        assert!(RELEASED.load(Ordering::Acquire));
        // The kept service never received a signal and still runs.
        assert_eq!(manager.peek_signal(service_identifier), Ok(None));

        let (stubborn, stubborn_identifier) = manager
            .spawn(root, "Stubborn", Some(spawner), async |_| {
                while !STOP_STUBBORN.load(Ordering::Acquire) {
                    Manager::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
        let started = Instant::now();
        assert_eq!(
            stop(
                manager,
                root,
                &[service_identifier],
                clock(),
                Duration::from_millis(100)
            )
            .await,
            Err(Error::Timeout)
        );
        assert!(started.elapsed() >= Duration::from_millis(100));
        // Timed-out tasks stay registered with their state intact.
        assert!(manager.get_parent(stubborn_identifier).is_ok());
        assert_eq!(
            manager.peek_signal(stubborn_identifier),
            Ok(Some(Signal::Termination))
        );

        STOP_STUBBORN.store(true, Ordering::Release);
        stubborn.join().await;
        service.join().await;
    }

    /// The pending signal of `task` after more than one check of [`stop`].
    async fn signal_after_a_check(task: TaskIdentifier) -> task::Result<Option<Signal>> {
        Manager::sleep(3 * POLL_INTERVAL).await;
        task::test_manager().peek_signal(task)
    }

    #[task::test]
    async fn a_new_task_with_a_used_identifier_gets_no_signal() {
        let manager = task::test_manager();
        let root = manager.get_current_task_identifier().await;
        let spawner = manager.get_spawner(root).unwrap();
        let (session, session_identifier) = manager
            .spawn(root, "Session", Some(spawner), async move |task| {
                let manager = task::test_manager();
                // One program ends at once, and one needs more time.
                for delay in [0, 200] {
                    manager
                        .spawn(task, "Program", Some(spawner), async move |task| {
                            let manager = task::test_manager();
                            while !termination_requested(manager, task).await {
                                Manager::sleep(Duration::from_millis(1)).await;
                            }
                            Manager::sleep(Duration::from_millis(delay)).await;
                        })
                        .await
                        .unwrap();
                }
                Manager::sleep(Duration::from_secs(1)).await;
            })
            .await
            .unwrap();
        while manager.get_children(session_identifier).unwrap().len() < 2 {
            Manager::sleep(Duration::from_millis(1)).await;
        }
        let ended = manager.get_children(session_identifier).unwrap()[0];

        let other = async {
            while manager.get_parent(ended).is_ok() {
                Manager::sleep(Duration::from_millis(1)).await;
            }
            let (other, identifier) = manager
                .spawn(root, "Other", Some(spawner), async move |task| {
                    let manager = task::test_manager();
                    let (child, _) = manager
                        .spawn(task, "Child", Some(spawner), signal_after_a_check)
                        .await
                        .unwrap();
                    (child.join().await, signal_after_a_check(task).await)
                })
                .await
                .unwrap();
            assert_eq!(identifier, ended);
            assert_eq!(other.join().await, (Ok(None), Ok(None)));
        };
        let stop = stop(
            manager,
            session_identifier,
            &[],
            clock(),
            Duration::from_secs(2),
        );
        assert_eq!(embassy_futures::join::join(stop, other).await.0, Ok(()));
        session.join().await;
    }
}
