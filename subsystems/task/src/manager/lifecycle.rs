use super::{Inner, Manager, Metadata, SpawnerIdentifier, spawner::SpawnerReservation};
use crate::{Error, JoinHandle, Result, TaskIdentifier, deadline_after_nanoseconds};
use alloc::boxed::Box;
use alloc::string::String;
use core::{
    future::{Future, poll_fn},
    pin::Pin,
    task::{Context, Poll, RawWakerVTable, Waker},
    time::Duration,
};
use embassy_executor::{
    SpawnToken, Spawner,
    raw::{AvailableTask, TaskStorage},
};
use embassy_time::Timer;

use portable_atomic::{AtomicPtr, Ordering};

static EMBASSY_WAKER_VTABLE: AtomicPtr<RawWakerVTable> = AtomicPtr::new(core::ptr::null_mut());

fn remember_vtable(vtable: &'static RawWakerVTable) {
    EMBASSY_WAKER_VTABLE.store(core::ptr::from_ref(vtable).cast_mut(), Ordering::Relaxed);
}

pub(super) fn embassy_vtable() -> *const RawWakerVTable {
    EMBASSY_WAKER_VTABLE.load(Ordering::Relaxed)
}

/// Only TaskStorage polls this wrapper, so its context is an Embassy context.
/// Embassy 0.10 keeps try_task_from_waker private. Remember its vtable here
/// to reject foreign wakers before reading their opaque task identity.
/// This avoids relying on TaskRef's layout or private executor symbols.
pub(super) struct TaskFuture {
    future: Pin<Box<dyn Future<Output = ()>>>,
    #[cfg(feature = "crash")]
    active_task: crate::active_task::ActiveTask,
    #[cfg(feature = "metrics")]
    instrumentation: crate::metrics::TaskInstrumentation,
}

// SAFETY: Embassy needs `Send` only to enqueue a token through a `SendSpawner`;
// the storage itself is Sync whatever its future. `spawn_on` enqueues through
// the caller's !Send `Spawner`, so its futures never leave the executor thread.
// `spawn_send` futures cross threads exactly once, before their first poll,
// while their state is only the captures checked `Send` there. Embassy then
// creates the user future, polls it and drops it on the target executor only.
// This is the contract of Embassy's `_spawn_async_fn` for `#[task]` functions.
unsafe impl Send for TaskFuture {}

impl Future for TaskFuture {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        remember_vtable(cx.waker().vtable());
        #[cfg(feature = "crash")]
        let _active_task = self.active_task.enter();
        #[cfg(feature = "metrics")]
        {
            // Both times are read inside the executor's write sections, so
            // readers rarely extrapolate a finished poll; they clamp the rest.
            let instrumentation = self.instrumentation;
            let _period = PollPeriod {
                instrumentation,
                start: instrumentation.executor.begin_poll(),
            };
            self.future.as_mut().poll(cx)
        }
        #[cfg(not(feature = "metrics"))]
        self.future.as_mut().poll(cx)
    }
}

#[cfg(feature = "metrics")]
struct PollPeriod {
    instrumentation: crate::metrics::TaskInstrumentation,
    start: u64,
}

#[cfg(feature = "metrics")]
impl Drop for PollPeriod {
    #[inline]
    fn drop(&mut self) {
        let end = self.instrumentation.executor.end_period();
        self.instrumentation
            .task
            .record_poll(end.saturating_sub(self.start));
    }
}

impl Manager {
    /// Spawn on the calling executor. An explicit foreign executor is rejected;
    /// use `spawn_send` to start work on another executor.
    /// Desktop and browser synchronous adapters may use the spawner registered on this thread.
    #[expect(
        clippy::manual_async_fn,
        reason = "an `async fn` keeps `function` two times in its future (Core #1225)"
    )]
    pub fn spawn<FunctionType, FutureType, ReturnType>(
        &'static self,
        parent_task: TaskIdentifier,
        name: &str,
        spawner: Option<usize>,
        function: FunctionType,
    ) -> impl Future<Output = Result<(JoinHandle<ReturnType>, TaskIdentifier)>>
    where
        FunctionType: FnOnce(TaskIdentifier) -> FutureType + 'static,
        FutureType: Future<Output = ReturnType> + 'static,
        ReturnType: 'static,
    {
        async move {
            let local = Self::local_spawner().await?;
            self.spawn_on(local, parent_task, name, spawner, function)
        }
    }

    /// Bootstrap or spawn using a caller-owned local spawner. Its !Send type
    /// enforces Embassy's thread affinity, including before the first poll.
    pub fn spawn_on<FunctionType, FutureType, ReturnType>(
        &'static self,
        local: Spawner,
        parent_task: TaskIdentifier,
        name: &str,
        spawner: Option<usize>,
        function: FunctionType,
    ) -> Result<(JoinHandle<ReturnType>, TaskIdentifier)>
    where
        FunctionType: FnOnce(TaskIdentifier) -> FutureType + 'static,
        FutureType: Future<Output = ReturnType> + 'static,
        ReturnType: 'static,
    {
        self.enqueue(
            Some(local.executor_id()),
            spawner,
            parent_task,
            name,
            function,
            |token, _| local.spawn(token),
        )
    }

    /// Spawn a Send future on a specific registered executor.
    ///
    /// The task stays on that executor until it exits. An invalid identifier
    /// returns `InvalidSpawnerIdentifier`.
    ///
    /// ```compile_fail
    /// fn non_send_future(manager: &'static task::Manager, executor: task::SpawnerIdentifier) {
    ///     let root = task::Manager::ROOT_TASK_IDENTIFIER;
    ///     manager.spawn_on_executor(root, "", executor, |_| async {
    ///         let local = std::rc::Rc::new(());
    ///         task::yield_now().await;
    ///         drop(local);
    ///     }).unwrap();
    /// }
    /// ```
    pub fn spawn_on_executor<FunctionType, FutureType, ReturnType>(
        &'static self,
        parent_task: TaskIdentifier,
        name: &str,
        executor: SpawnerIdentifier,
        function: FunctionType,
    ) -> Result<(JoinHandle<ReturnType>, TaskIdentifier)>
    where
        FunctionType: FnOnce(TaskIdentifier) -> FutureType + Send + 'static,
        FutureType: Future<Output = ReturnType> + Send + 'static,
        ReturnType: Send + 'static,
    {
        self.spawn_send(parent_task, name, Some(executor), function)
    }

    /// Spawn on any registered executor: `spawner`, or the least-loaded one.
    /// Only the closure and the result cross threads. The closure runs on the
    /// target executor, so its future may be !Send, as with Embassy's tasks.
    /// ```
    /// fn remote(manager: &'static task::Manager) {
    ///     let state = portable_atomic_util::Arc::new(());
    ///     let root = task::Manager::ROOT_TASK_IDENTIFIER;
    ///     let _ = manager.spawn_send(root, "", None, move |_| async move {
    ///         let local = std::rc::Rc::new(state);
    ///         task::yield_now().await;
    ///         drop(local)
    ///     });
    /// }
    /// ```
    /// ```compile_fail
    /// fn capture(manager: &'static task::Manager) {
    ///     let state = std::rc::Rc::new(());
    ///     let root = task::Manager::ROOT_TASK_IDENTIFIER;
    ///     let _ = manager.spawn_send(root, "", None, move |_| async move { drop(state) });
    /// }
    /// ```
    /// ```compile_fail
    /// fn output(manager: &'static task::Manager) {
    ///     let root = task::Manager::ROOT_TASK_IDENTIFIER;
    ///     let _ = manager.spawn_send(root, "", None, |_| async { std::rc::Rc::new(()) });
    /// }
    /// ```
    pub fn spawn_send<FunctionType, FutureType, ReturnType>(
        &'static self,
        parent_task: TaskIdentifier,
        name: &str,
        spawner: Option<usize>,
        function: FunctionType,
    ) -> Result<(JoinHandle<ReturnType>, TaskIdentifier)>
    where
        FunctionType: FnOnce(TaskIdentifier) -> FutureType + Send + 'static,
        FutureType: Future<Output = ReturnType> + 'static,
        ReturnType: Send + 'static,
    {
        // The task future owns only these, plus Send identifiers and name,
        // until its first poll on the target executor (see TaskFuture's Send).
        fn sendable<T: Send>(_: &T) {}
        sendable(&self);
        sendable(&function);
        self.enqueue(
            None,
            spawner,
            parent_task,
            name,
            function,
            |token, reservation| reservation.send.spawn(token),
        )
    }

    /// Reserve a spawner, register a task and claim a slot for it in one
    /// critical section, then enqueue it after releasing the lock; any failure
    /// rolls back. `function` stays outside the critical section until a slot
    /// is claimed, so that its drop code never runs while the manager is
    /// locked.
    fn enqueue<FunctionType, FutureType, ReturnType>(
        &'static self,
        executor: Option<usize>,
        spawner: Option<SpawnerIdentifier>,
        parent_task: TaskIdentifier,
        name: &str,
        function: FunctionType,
        start: impl FnOnce(SpawnToken<TaskFuture>, &SpawnerReservation),
    ) -> Result<(JoinHandle<ReturnType>, TaskIdentifier)>
    where
        FunctionType: FnOnce(TaskIdentifier) -> FutureType + 'static,
        FutureType: Future<Output = ReturnType> + 'static,
        ReturnType: 'static,
    {
        let task_name = String::from(name);
        let mut function = Some(function);
        let (parent, child) = JoinHandle::new();
        let mut child = Some(child);
        let mut removed = None;
        let result = self.with(|inner| {
            let reservation = self.reserve_spawner(executor, spawner)?;
            let selected = reservation.identifier;
            let mut build = |identifier: TaskIdentifier| -> Pin<Box<dyn Future<Output = ()>>> {
                // enqueue_inner calls this closure once, after it claims a slot.
                let function = function.take().unwrap();
                let child = child.take().unwrap();
                #[cfg(all(feature = "profiling", target_os = "linux"))]
                let profiling_name = String::from(name);
                let future = async move {
                    #[cfg(all(feature = "profiling", target_os = "linux"))]
                    let result = crate::profiling::instrument(
                        self as *const Manager as usize,
                        identifier.into(),
                        &profiling_name,
                        selected,
                        function(identifier),
                    )
                    .await;
                    #[cfg(not(all(feature = "profiling", target_os = "linux")))]
                    let result = function(identifier).await;
                    // Complete metadata cleanup before publishing the result.
                    let _ = self.unregister(identifier);
                    child.signal(result);
                };
                #[cfg(feature = "test_harness")]
                let future = crate::test_executor::MeasuredFuture::new(
                    core::any::type_name::<FunctionType>(),
                    future,
                );
                Box::pin(future)
            };
            let result = Self::enqueue_inner(
                inner,
                &reservation,
                parent_task,
                task_name,
                name,
                &mut build,
                &mut removed,
            );
            match result {
                Ok((token, identifier)) => Ok((token, reservation, identifier)),
                Err(error) => {
                    self.release_spawner(selected);
                    Err(error)
                }
            }
        });
        // On failure, `function` is still here and drops after the critical section.
        drop(function);
        drop(removed);
        result.map(|(token, reservation, identifier)| {
            // Wake the executor outside the critical section.
            start(token, &reservation);
            (parent, identifier)
        })
    }

    /// Register a task and claim a slot for it. `build` boxes the task
    /// future; it runs once, only when a slot is claimed. This function is
    /// not generic, so all spawn sites share one copy of it.
    fn enqueue_inner(
        inner: &mut Inner,
        reservation: &SpawnerReservation,
        parent_task: TaskIdentifier,
        task_name: String,
        #[cfg_attr(not(feature = "crash"), allow(unused_variables))] name: &str,
        build: &mut dyn FnMut(TaskIdentifier) -> Pin<Box<dyn Future<Output = ()>>>,
        removed: &mut Option<Metadata>,
    ) -> Result<(SpawnToken<TaskFuture>, TaskIdentifier)> {
        let (identifier, task_index) = Self::register_inner(inner, parent_task, task_name)?;
        // TaskStorage is retained forever: stale wakers and queued exited
        // tasks can still touch its header. Only the boxed future is freed
        // by Embassy's drop_in_place on Poll::Ready. Claiming fails while
        // Embassy still owns a slot, so reuse is executor-safe, including
        // on another executor, which Embassy explicitly allows.
        loop {
            for (index, slot) in inner.slots.iter().enumerate() {
                if let Some(available) = AvailableTask::claim(slot) {
                    let future = build(identifier);
                    #[cfg(feature = "metrics")]
                    let instrumentation = crate::metrics::TaskInstrumentation {
                        task: inner.counters[index],
                        executor: reservation.counters,
                    };
                    // The claim orders this reset after the previous
                    // task's last poll, so the slot has one writer.
                    #[cfg(feature = "metrics")]
                    instrumentation.task.reset();
                    #[cfg(not(feature = "metrics"))]
                    let _ = index;
                    let token = available.initialize(move || TaskFuture {
                        future,
                        #[cfg(feature = "crash")]
                        active_task: crate::active_task::ActiveTask::new(identifier, name),
                        #[cfg(feature = "metrics")]
                        instrumentation,
                    });
                    // Embassy's id() truncates pointers to u32 on 64-bit hosts.
                    // Use the full public waker data identity instead; TaskStorage
                    // is repr(C), with its header at offset zero.
                    let internal = core::ptr::from_ref(*slot) as usize;
                    // The task table has stayed locked and no entry has moved
                    // since registration returned this index.
                    let metadata = &mut inner.tasks[task_index];
                    metadata.internal_identifier = internal;
                    metadata.spawner_identifier = reservation.identifier;
                    #[cfg(feature = "metrics")]
                    {
                        metadata.instrumentation = Some(instrumentation);
                    }
                    return Ok((token, identifier));
                }
            }
            if inner.slots.len() >= inner.maximum_tasks {
                *removed = Some(inner.tasks.remove(task_index));
                return Err(Error::TooManyTasks);
            }
            // Two slots per allocation, capped exactly at the configured limit.
            let first = inner.slots.len();
            let count = (inner.maximum_tasks - first).min(2);
            if inner.static_slots.is_empty() {
                let chunk = (0..count)
                    .map(|_| TaskStorage::<TaskFuture>::new())
                    .collect::<alloc::vec::Vec<_>>()
                    .into_boxed_slice();
                inner.slots.extend(Box::leak(chunk).iter());
            } else {
                inner.slots.extend(
                    inner.static_slots[first..first + count]
                        .iter()
                        .map(|slot| &slot.0),
                );
            }
            #[cfg(feature = "metrics")]
            {
                let counters = (0..count)
                    .map(|_| crate::metrics::TaskCounters::new())
                    .collect::<alloc::vec::Vec<_>>()
                    .into_boxed_slice();
                inner.counters.extend(Box::leak(counters).iter());
            }
        }
    }

    /// Wait for `duration`. The wait ends at the next clock tick after the duration elapsed, never
    /// earlier. A duration longer than `u64::MAX` nanoseconds waits as long as possible.
    pub async fn sleep(duration: Duration) {
        let nanoseconds = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        Timer::at(deadline_after_nanoseconds(nanoseconds)).await
    }

    /// Return an error under block_on or any executor with a foreign waker.
    pub async fn get_current_internal_identifier() -> Result<usize> {
        poll_fn(|context| Poll::Ready(Self::get_internal_identifier_of(context.waker()))).await
    }

    fn get_internal_identifier_of(waker: &Waker) -> Result<usize> {
        if core::ptr::eq(waker.vtable(), embassy_vtable()) {
            Ok(waker.data() as usize)
        } else {
            Err(Error::ThreadNotRegistered)
        }
    }

    /// Return the identifier of the task that calls this function.
    ///
    /// The first Embassy task that calls this function on a manager without a root task becomes the
    /// root task.
    ///
    /// # Errors
    ///
    /// Return [`Error::ThreadNotRegistered`] if the caller is not a registered task of this
    /// manager.
    pub async fn try_get_current_task_identifier(&self) -> Result<TaskIdentifier> {
        poll_fn(|context| Poll::Ready(self.get_task_identifier_of_waker(context.waker()))).await
    }

    // Many crates await the two public functions. The code is in functions that are not
    // asynchronous, so that the image holds it one time (decision record 0392).
    #[inline(never)]
    fn get_task_identifier_of_waker(&self, waker: &Waker) -> Result<TaskIdentifier> {
        self.get_task_identifier_of(Self::get_internal_identifier_of(waker)?)
    }

    #[inline(never)]
    fn expect_task_identifier_of_waker(&self, waker: &Waker) -> TaskIdentifier {
        self.get_task_identifier_of_waker(waker)
            .expect("task is not registered")
    }

    /// Return the task that runs in the slot at address `internal`, or adopt
    /// it as the root task of a manager that has none.
    fn get_task_identifier_of(&self, internal: usize) -> Result<TaskIdentifier> {
        let known = self.with(|inner| {
            if let Some(metadata) = inner.find_internal(internal) {
                return Ok(Some(metadata.identifier));
            }
            // A new independent manager may adopt its first Embassy task as root.
            // Once established, an unknown task can never replace it.
            if inner.root_established {
                return Err(Error::ThreadNotRegistered);
            }
            Ok(None)
        })?;
        match known {
            Some(identifier) => Ok(identifier),
            None => self.adopt_root(internal),
        }
    }

    #[cold]
    fn adopt_root(&self, internal: usize) -> Result<TaskIdentifier> {
        let name = String::from("Root");
        self.with(|inner| {
            // Another executor can adopt its task between the two critical sections.
            if let Some(metadata) = inner.find_internal(internal) {
                return Ok(metadata.identifier);
            }
            if inner.root_established {
                return Err(Error::ThreadNotRegistered);
            }
            let (root, index) = Self::register_inner(inner, Self::ROOT_TASK_IDENTIFIER, name)?;
            inner.tasks[index].internal_identifier = internal;
            Ok(root)
        })
    }

    /// Compatibility API. Unknown tasks fail closed; use the fallible variant
    /// when callers need to handle missing registration.
    pub async fn get_current_task_identifier(&self) -> TaskIdentifier {
        poll_fn(|context| Poll::Ready(self.expect_task_identifier_of_waker(context.waker()))).await
    }
}
