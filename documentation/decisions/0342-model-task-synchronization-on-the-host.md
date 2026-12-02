# 0342. Model task synchronization on the host

- Status: Accepted
- Date: 2026-12-02
- Source: Recorded ([Core #1046](https://github.com/xila-project/core/issues/1046))
- Crates: `task`, `tests/concurrency/`
- Review trigger: A change to counter ordering, spawner reservations or task slot ownership.

## Context

The task subsystem has threaded stress tests. These tests run the schedules that the host provides. Multi-core execution also requires checks for rare interleavings and weak-memory observations.

## Decision

Use Loom on Rust 1.97. Run `mise run test:concurrency` locally and in primary CI. Use small models to enumerate schedules for each protocol.

- The sequence lock tests run the production `Words` implementation in [`metrics.rs`](../../subsystems/task/src/metrics.rs). They check that each sample contains complete 64-bit counters from one write. They also check that the reader stops retrying while a write is in progress and can sample after the writer finishes. They supply clock values to the timed reads and writes.
- A separate host workspace models the high-water clamp, a reusable spawner identifier and a single task slot. The tests check that clamped samples never decrease, reservations prevent removal, and competing spawns reset a reclaimed slot once. They also check that the reset is visible to the next executor before it polls the task.
- The `xila_task_loom` test configuration replaces the portable atomics and fences in `Words` with Loom primitives. Its retry loop yields to the model scheduler. This configuration has a separate name because the generic `loom` setting also changes an Embassy dependency. The host workspace uses a model mutex for Embassy critical sections and models the task-slot claim and run-queue publication. The board-specific critical section, executor and atomic implementations remain outside the models.
- The graphics session and virtual file system locks use Embassy synchronization. Their atomic pointers and flags store independent values. The test scope covers the custom task protocols.

## Impact on the design priorities

- RAM and CPU time: no runtime changes.
- Flash memory: release builds of `xila-task` on `thumbv7em-none-eabihf` produced byte-identical `.text` and `.text.*` section contents before and after the change. The totals were 17,088 bytes with metrics disabled and 25,456 bytes with metrics enabled. The full archives differ. The baseline was `27c409d009fca6664e9a202830e1f56f0579dbcc`.
- Security and stability: CI explores the modeled interleavings and memory orderings. Loom models `SeqCst` fences and omits some behaviors of the full C11 memory model, such as some load-buffering executions.
- Maintainability: the sequence lock tests exercise changes to the production code. Update the external models when the management or clamping protocols change. The host test workspace has its own lockfile.

## Alternatives that were rejected

Shuttle samples schedules efficiently with randomized exploration. Its atomic model treats relaxed operations as sequentially consistent. This misses weak-memory observations that matter to the sequence lock.

Replacing the Embassy implementations would require changes across dependency boundaries. The host workspace models their synchronization contracts with a small state space.

## References

- [0050. Make task activity metrics optional and portable](0050-task-metrics.md)
- [0066. Make cross-executor task placement explicit](0066-executor-placement.md)
- [Loom memory-model coverage](https://docs.rs/crate/loom/0.7.3/source/README.md)
- [Shuttle atomic ordering](https://docs.rs/shuttle/0.9.11/shuttle/sync/atomic/index.html)
