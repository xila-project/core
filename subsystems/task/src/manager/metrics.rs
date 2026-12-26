use super::Manager;
use crate::{
    TaskIdentifier,
    metrics::{
        ExecutorMetricsSlot, MetricsError, MetricsSample, RuntimeMemory, RuntimeMemoryGuard,
        TaskMetrics,
    },
};

impl Manager {
    /// Read cumulative counters into caller-provided storage without allocation.
    ///
    /// The returned counts include all registered tasks and distinct executors
    /// with a spawner registration. Each slice receives the lesser of its
    /// length and its corresponding count. Tasks are ordered by task identifier.
    /// Executors are ordered by their lowest spawner registration. After a
    /// successful sample, only the written prefix of each slice is valid.
    /// Later entries are unchanged and can hold records from an earlier sample.
    /// Pass an empty slice to count records without reading their counters.
    ///
    /// See [`crate::metrics`] for how to compute loads from successive samples.
    /// Call from a task or thread context. Platform critical sections can
    /// require coordination with another core.
    ///
    /// # Errors
    ///
    /// Returns [`MetricsError::Unavailable`] without the `metrics` feature,
    /// without reading the clock, locks or slices. Returns
    /// [`MetricsError::Busy`] if a writer prevents a consistent read. After a
    /// busy result, the contents of both slices are unspecified. They can
    /// contain both new and stale records. Use the records only on success.
    #[cfg_attr(not(feature = "metrics"), inline(always))]
    pub fn sample_metrics(
        &self,
        executors: &mut [ExecutorMetricsSlot],
        tasks: &mut [TaskMetrics],
    ) -> Result<MetricsSample, MetricsError> {
        #[cfg(feature = "metrics")]
        {
            use crate::metrics::{ExecutorMetricsSlotState, now, ticks_to_nanoseconds};

            // A caller that already holds the table, from inside the
            // critical section, gets `Busy` instead of a panic. Store raw
            // ticks here and convert to nanoseconds after leaving the lock.
            let task_count = self.0.lock(|inner| {
                let inner = inner.try_borrow().map_err(|_| MetricsError::Busy)?;
                for (record, metadata) in tasks.iter_mut().zip(inner.tasks.iter()) {
                    let (sample, executor) = match metadata.instrumentation {
                        Some(instrumentation) => (
                            instrumentation.task.sample().ok_or(MetricsError::Busy)?,
                            Some(instrumentation.executor.executor()),
                        ),
                        None => (Default::default(), None),
                    };
                    *record = TaskMetrics {
                        identifier: metadata.identifier,
                        generation: metadata.generation,
                        spawner: metadata.spawner_identifier,
                        executor,
                        polls: sample.polls,
                        busy_nanoseconds: sample.busy,
                        longest_poll_nanoseconds: sample.longest_poll,
                        runtime_memory: metadata.runtime_memory,
                    };
                }
                Ok(inner.tasks.len())
            })?;
            for record in tasks.iter_mut().take(task_count) {
                record.busy_nanoseconds = ticks_to_nanoseconds(record.busy_nanoseconds);
                record.longest_poll_nanoseconds =
                    ticks_to_nanoseconds(record.longest_poll_nanoseconds);
            }

            // Stage only the references that fit. Read the counters outside
            // the critical section because a writer can need it on another core.
            let executor_count = self.1.lock(|spawners| {
                let mut count = 0;
                for &(identifier, ref state) in spawners.borrow().iter() {
                    if state.primary {
                        if let Some(slot) = executors.get_mut(count) {
                            slot.0 = ExecutorMetricsSlotState::Pending(identifier, state.counters);
                        }
                        count += 1;
                    }
                }
                count
            });
            for slot in executors.iter_mut().take(executor_count) {
                if let ExecutorMetricsSlotState::Pending(identifier, counters) = slot.0 {
                    slot.0 = ExecutorMetricsSlotState::Sampled(
                        counters.sample(identifier).ok_or(MetricsError::Busy)?,
                    );
                }
            }

            Ok(MetricsSample {
                timestamp_nanoseconds: ticks_to_nanoseconds(now()),
                task_count,
                executor_count,
            })
        }
        #[cfg(not(feature = "metrics"))]
        {
            let _ = (executors, tasks);
            Err(MetricsError::Unavailable)
        }
    }

    /// Record the memory owned by one runtime on behalf of `task` until the
    /// returned guard is dropped.
    ///
    /// Dropping the guard restores the previous report if the same task
    /// registration is still active. If `task` is not registered, the guard
    /// holds nothing. Without the `metrics` feature, this function does
    /// nothing and returns a zero-sized guard.
    #[cfg_attr(not(feature = "metrics"), inline(always))]
    pub fn report_runtime_memory(
        &self,
        task: TaskIdentifier,
        memory: RuntimeMemory,
    ) -> RuntimeMemoryGuard<'_> {
        #[cfg(feature = "metrics")]
        {
            let state = self
                .with_task(task, |metadata| {
                    let previous = metadata.runtime_memory.replace(memory);
                    crate::metrics::RuntimeMemoryState {
                        manager: self,
                        task,
                        generation: metadata.generation,
                        previous,
                    }
                })
                .ok();
            RuntimeMemoryGuard { state }
        }
        #[cfg(not(feature = "metrics"))]
        {
            let _ = (task, memory);
            RuntimeMemoryGuard {
                _manager: core::marker::PhantomData,
            }
        }
    }

    #[cfg(feature = "metrics")]
    pub(crate) fn restore_runtime_memory(
        &self,
        task: TaskIdentifier,
        generation: u64,
        previous: Option<RuntimeMemory>,
    ) {
        let _ = self.with_task(task, |metadata| {
            if metadata.generation == generation {
                metadata.runtime_memory = previous;
            }
        });
    }
}
