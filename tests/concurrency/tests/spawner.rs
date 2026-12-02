use loom::{
    model,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Reservation {
    executor: u32,
}

struct Registration {
    executor: u32,
    tasks: usize,
}

// One reusable identifier models the check and update under Manager's spawner
// registry lock. Executor identities make reuse of the identifier observable.
#[derive(Default)]
struct Registry(Mutex<Option<Registration>>);

#[derive(Debug, PartialEq, Eq)]
enum UnregisterError {
    Missing,
    Reserved,
}

impl Registry {
    fn register(&self, executor: u32) {
        let mut registration = self.0.lock().unwrap();
        assert!(registration.is_none());
        *registration = Some(Registration { executor, tasks: 0 });
    }

    fn reserve(&self) -> Option<Reservation> {
        let mut registration = self.0.lock().unwrap();
        let state = registration.as_mut()?;
        state.tasks += 1;
        Some(Reservation {
            executor: state.executor,
        })
    }

    fn unregister(&self) -> Result<(), UnregisterError> {
        let mut registration = self.0.lock().unwrap();
        let state = registration.as_ref().ok_or(UnregisterError::Missing)?;
        if state.tasks != 0 {
            return Err(UnregisterError::Reserved);
        }
        *registration = None;
        Ok(())
    }

    fn release(&self, reservation: Reservation) {
        let mut registration = self.0.lock().unwrap();
        let state = registration
            .as_mut()
            .expect("reserved registration removed");
        assert_eq!(state.executor, reservation.executor);
        assert!(state.tasks > 0);
        state.tasks -= 1;
    }
}

#[test]
fn reservations_prevent_registration_reuse_until_release() {
    model(|| {
        let registry = Arc::new(Registry::default());
        registry.register(1);

        let competing_registry = registry.clone();
        let replacement = thread::spawn(move || {
            // Reserve can win before removal, miss the empty registry,
            // or select the replacement. Removal while reserved must fail.
            match competing_registry.unregister() {
                Ok(()) => {
                    competing_registry.register(2);
                    2
                }
                Err(UnregisterError::Reserved) => 1,
                Err(UnregisterError::Missing) => panic!("initial registration disappeared"),
            }
        });

        if let Some(reservation) = registry.reserve() {
            assert_eq!(registry.unregister(), Err(UnregisterError::Reserved));
            // Failed enqueue rolls back the reservation. Task exit also
            // removes one count under the same lock.
            registry.release(reservation);
        }

        let executor = replacement.join().unwrap();
        let reservation = registry.reserve().unwrap();
        assert_eq!(reservation.executor, executor);
        // Any count left by the first reservation would prevent removal.
        registry.release(reservation);
        assert_eq!(registry.unregister(), Ok(()));
        assert_eq!(registry.reserve(), None);
    });
}

const SPAWNED: u32 = 1;
const RUN_QUEUED: u32 = 2;

struct TaskSlot {
    // Embassy claim checks both bits. The old executor can still have a
    // queued header after the future exits.
    state: AtomicU32,
    polls: AtomicU32,
}

impl TaskSlot {
    fn claim_and_reset(&self) -> bool {
        if self
            .state
            .compare_exchange(0, SPAWNED | RUN_QUEUED, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        // The acquire side of the claim orders reset after the old
        // executor's final counter update, which is outside the slot table lock.
        assert_eq!(self.polls.load(Ordering::Relaxed), 2);
        self.polls.store(0, Ordering::Relaxed);
        true
    }
}

#[test]
fn competing_spawns_reset_a_reused_slot_once() {
    model(|| {
        let slot = Arc::new(TaskSlot {
            state: AtomicU32::new(SPAWNED | RUN_QUEUED),
            polls: AtomicU32::new(1),
        });
        let old_slot = slot.clone();
        let old_executor = thread::spawn(move || {
            old_slot.polls.store(2, Ordering::Relaxed);
            old_slot.state.fetch_and(!SPAWNED, Ordering::AcqRel);
            old_slot.state.fetch_and(!RUN_QUEUED, Ordering::AcqRel);
        });

        // Manager holds its write lock while searching and resetting slots.
        let table = Arc::new(Mutex::new(()));
        let other_table = table.clone();
        let other_slot = slot.clone();
        let competing_spawn = thread::spawn(move || {
            let _table = other_table.lock().unwrap();
            other_slot.claim_and_reset()
        });

        let claimed = {
            let _table = table.lock().unwrap();
            slot.claim_and_reset()
        };
        let other_claimed = competing_spawn.join().unwrap();
        old_executor.join().unwrap();
        assert!(!(claimed && other_claimed));

        if !claimed && !other_claimed {
            assert!(slot.claim_and_reset());
        }
        assert_eq!(slot.polls.load(Ordering::Relaxed), 0);
    });
}

#[test]
fn first_poll_on_another_executor_sees_the_reset() {
    model(|| {
        let slot = Arc::new(TaskSlot {
            state: AtomicU32::new(0),
            polls: AtomicU32::new(2),
        });
        let queued = Arc::new(AtomicBool::new(false));
        let other_slot = slot.clone();
        let other_queue = queued.clone();
        let new_executor = thread::spawn(move || {
            // Model the run queue's publication edge. The first poll can
            // run as soon as the enqueue becomes visible.
            while !other_queue.load(Ordering::Acquire) {
                thread::yield_now();
            }
            assert_eq!(other_slot.polls.load(Ordering::Relaxed), 0);
        });

        {
            assert!(slot.claim_and_reset());
            queued.store(true, Ordering::Release);
        }
        new_executor.join().unwrap();
    });
}
