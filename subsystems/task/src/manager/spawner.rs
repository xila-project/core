use super::Manager;
use crate::{Error, Result, TaskIdentifier};
use embassy_executor::{SendSpawner, Spawner};

/// Identifier of a registered spawner.
pub type SpawnerIdentifier = usize;

pub(crate) struct SpawnerState {
    #[cfg(not(feature = "metrics"))]
    executor: usize,
    /// Embassy's thread-safe enqueue handle, used only by `spawn_send`.
    pub send: SendSpawner,
    pub tasks: usize,
    #[cfg(feature = "metrics")]
    pub counters: &'static crate::metrics::ExecutorCounters,
    /// This registration has the lowest identifier for its executor.
    #[cfg(feature = "metrics")]
    pub primary: bool,
}

impl SpawnerState {
    fn executor(&self) -> usize {
        #[cfg(feature = "metrics")]
        return self.counters.executor();
        #[cfg(not(feature = "metrics"))]
        self.executor
    }
}

/// Entry of the spawner table, which is sorted by identifier.
pub(crate) type SpawnerEntry = (SpawnerIdentifier, SpawnerState);

/// Return the position of a registration, or where to insert it.
fn position(spawners: &[SpawnerEntry], identifier: SpawnerIdentifier) -> Option<usize> {
    spawners
        .binary_search_by_key(&identifier, |&(key, _)| key)
        .ok()
}

pub(super) struct SpawnerReservation {
    pub identifier: SpawnerIdentifier,
    pub send: SendSpawner,
    #[cfg(feature = "metrics")]
    pub counters: &'static crate::metrics::ExecutorCounters,
}

#[cfg(feature = "metrics")]
fn primary_registration<'map>(
    spawners: &'map mut [SpawnerEntry],
    counters: &'static crate::metrics::ExecutorCounters,
) -> Option<(SpawnerIdentifier, &'map mut SpawnerState)> {
    spawners
        .iter_mut()
        .find(|(_, state)| core::ptr::eq(state.counters, counters))
        .map(|(identifier, state)| (*identifier, state))
}

// Spawner is deliberately !Send. Never store it in the shared manager.
#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "windows",
    target_arch = "wasm32"
))]
std::thread_local! {
    static LOCAL_SPAWNER: core::cell::Cell<Option<Spawner>> = const { core::cell::Cell::new(None) };
}

impl Manager {
    /// Register an Embassy spawner with the manager and return its identifier.
    /// With metrics enabled, keep its executor alive for the life of the program.
    ///
    /// # Errors
    ///
    /// Return [`Error::TooManySpawners`] if all identifiers are in use.
    pub fn register_spawner(&'static self, spawner: Spawner) -> Result<SpawnerIdentifier> {
        #[cfg(feature = "metrics")]
        let counters = crate::metrics::ExecutorCounters::get(spawner.executor_id());
        let identifier = self.1.lock(|spawners| {
            let mut spawners = spawners.borrow_mut();
            // The lowest free identifier is the first index whose entry has
            // a different identifier, because identifiers start at 0.
            let index = spawners
                .iter()
                .enumerate()
                .position(|(index, &(identifier, _))| identifier != index)
                .unwrap_or(spawners.len());
            if index == usize::MAX {
                return Err(Error::TooManySpawners);
            }
            let identifier = index;
            #[cfg(feature = "metrics")]
            let primary = match primary_registration(&mut spawners, counters) {
                Some((previous, state)) if previous > identifier => {
                    state.primary = false;
                    true
                }
                Some(_) => false,
                None => true,
            };
            spawners.insert(
                index,
                (
                    identifier,
                    SpawnerState {
                        #[cfg(not(feature = "metrics"))]
                        executor: spawner.executor_id(),
                        send: spawner.make_send(),
                        tasks: 0,
                        #[cfg(feature = "metrics")]
                        counters,
                        #[cfg(feature = "metrics")]
                        primary,
                    },
                ),
            );
            Ok(identifier)
        })?;
        #[cfg(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows",
            target_arch = "wasm32"
        ))]
        LOCAL_SPAWNER.set(Some(spawner));
        Ok(identifier)
    }

    /// Remove an idle registration; active registrations return `AlreadySet`.
    pub fn unregister_spawner(&'static self, identifier: SpawnerIdentifier) -> Result<()> {
        self.1.lock(|spawners| {
            let mut spawners = spawners.borrow_mut();
            let index = position(&spawners, identifier).ok_or(Error::NoSpawnerAvailable)?;
            let state = &spawners[index].1;
            if state.tasks != 0 {
                return Err(Error::AlreadySet);
            }
            #[cfg(feature = "metrics")]
            let primary_counters = state.primary.then_some(state.counters);
            spawners.remove(index);
            #[cfg(feature = "metrics")]
            if let Some(counters) = primary_counters
                && let Some((_, next)) = primary_registration(&mut spawners, counters)
            {
                next.primary = true;
            }
            Ok(())
        })
    }

    pub(super) async fn local_spawner() -> Result<Spawner> {
        // The checked waker guarantees the unsafe Embassy API's context contract.
        if Self::get_current_internal_identifier().await.is_ok() {
            return Ok(unsafe { Spawner::for_current_executor().await });
        }
        #[cfg(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "windows",
            target_arch = "wasm32"
        ))]
        if let Some(spawner) = LOCAL_SPAWNER.get() {
            return Ok(spawner);
        }
        Err(Error::ThreadNotRegistered)
    }

    /// Select and reserve a registration in one critical section. `executor`
    /// restricts the choice to the caller's executor; non-Send futures must
    /// never be transferred to another executor thread. Without a request,
    /// the least-loaded registration wins. Unregistering a reserved
    /// registration fails until `release_spawner` or task exit.
    pub(super) fn reserve_spawner(
        &self,
        executor: Option<usize>,
        requested: Option<SpawnerIdentifier>,
    ) -> Result<SpawnerReservation> {
        self.1.lock(|spawners| {
            let mut spawners = spawners.borrow_mut();
            let eligible = |state: &SpawnerState| executor.is_none_or(|e| state.executor() == e);
            let (identifier, state) = match requested {
                Some(identifier) => position(&spawners, identifier)
                    .map(|index| &mut spawners[index].1)
                    .filter(|state| eligible(state))
                    .map(|state| (identifier, state))
                    .ok_or(Error::InvalidSpawnerIdentifier)?,
                None => spawners
                    .iter_mut()
                    .filter(|(_, state)| eligible(state))
                    .min_by_key(|(_, state)| state.tasks)
                    .map(|(identifier, state)| (*identifier, state))
                    .ok_or(Error::NoSpawnerAvailable)?,
            };
            state.tasks += 1;
            Ok(SpawnerReservation {
                identifier,
                send: state.send,
                #[cfg(feature = "metrics")]
                counters: state.counters,
            })
        })
    }

    /// Undo a reservation whose task was never enqueued.
    pub(super) fn release_spawner(&self, identifier: SpawnerIdentifier) {
        self.1.lock(|spawners| {
            let mut spawners = spawners.borrow_mut();
            if let Some(index) = position(&spawners, identifier) {
                spawners[index].1.tasks -= 1;
            }
        });
    }

    /// Return the spawner that runs a task.
    ///
    /// # Errors
    ///
    /// Return [`Error::InvalidTaskIdentifier`] if the task does not exist.
    pub fn get_spawner(&self, task: TaskIdentifier) -> Result<SpawnerIdentifier> {
        self.with(|inner| Self::get_task(inner, task).map(|task| task.spawner_identifier))
    }
}
