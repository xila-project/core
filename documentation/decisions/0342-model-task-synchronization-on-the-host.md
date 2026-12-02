# 0342. Model task synchronization on the host

- Status: Accepted
- Date: 2026-12-02
- Source: Recorded ([Core #1046](https://github.com/xila-project/core/issues/1046))
- Crates: `task`, `tests/concurrency/`
- Review trigger: A change to counter ordering, spawner reservations or task slot ownership.

## Context

The task subsystem has threaded stress tests. These tests run the schedules that the host provides. Multi-core execution also requires checks for rare interleavings and weak-memory observations.

## Decision

Use Loom on Rust 1.97 in a separate host test workspace. Run `mise run test:concurrency` locally and in primary CI. Use small models to enumerate schedules for each protocol.

- The metrics models follow the load, store and fence order in [`metrics.rs`](../../subsystems/task/src/metrics.rs). They check for torn 64-bit counters, progress with a runnable writer and monotonic high-water results when raw samples decrease. They use supplied clock values to represent the clock inputs.
- The manager models represent a reusable spawner identifier and a single task slot. They check that reservations prevent removal, competing spawns reset a reclaimed slot once, and the next executor sees the reset before it polls the task.
- Loom observes its own synchronization types. Its 32-bit atomic operations replace `portable_atomic` in the models. A model mutex represents the exclusion and visibility guarantees of `embassy_sync`; a separate atomic operation represents task-slot claim and run-queue publication. The board-specific critical section, executor and atomic implementations remain outside the models.
- The graphics session and virtual file system locks use Embassy synchronization. Their atomic pointers and flags store independent values. The test scope covers the custom task protocols.

## Impact on the design priorities

- RAM and CPU time: no runtime changes.
- Flash memory: release builds of `xila-task` on `thumbv7em-none-eabihf` produced byte-identical archives before and after the change. The sum of `.text` and `.text.*` sections was 17,088 bytes with metrics disabled and 21,400 bytes with metrics enabled in both builds. The baseline was `a656fccacf0b5054a644420a04f3063882970717`.
- Security and stability: CI explores the modeled interleavings and memory orderings. Loom models `SeqCst` fences and omits some behaviors of the full C11 memory model, such as some load-buffering executions.
- Maintainability: update the host models when a production protocol changes. The test workspace has its own lockfile.

## Alternatives that were rejected

Shuttle samples schedules efficiently with randomized exploration. Its atomic model treats relaxed operations as sequentially consistent. This misses weak-memory observations that matter to the sequence lock.

Building the production crate with replaced atomics and locks would require conditional implementations and configuration for dependency boundaries. The separate workspace avoids changes to the production build and lets CI test a small state space.

## References

- [0050. Make task activity metrics optional and portable](0050-task-metrics.md)
- [0066. Make cross-executor task placement explicit](0066-executor-placement.md)
- [Loom memory-model coverage](https://docs.rs/crate/loom/0.7.3/source/README.md)
- [Shuttle atomic ordering](https://docs.rs/shuttle/0.9.11/shuttle/sync/atomic/index.html)
