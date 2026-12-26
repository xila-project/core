# 0354. Keep the task and account tables in sorted vectors behind a synchronous lock

- Status: Accepted
- Date: 2026-12-07
- Source: Recorded ([Core #1082](https://github.com/xila-project/core/issues/1082), [Core #1083](https://github.com/xila-project/core/issues/1083))
- Crates: `task`, `users`
- Review trigger: A task holds the task table across an await, a board needs more than about 50 tasks, accounts or groups, or a measured critical section is too long for an interrupt latency budget.

## Context

`task::Manager` guarded its task table with an asynchronous read-write lock, but no function awaited while it held the lock. Most of its public functions were `async` only to take this lock. Each caller kept its variables in its future across the lookup, and the compiler built one state machine for each call site. The lookup of the current task took the write lock, because the first lookup can adopt the root task.

The task table, its slot index, the spawner table, and the user, group and member tables of `users::Manager` were `BTreeMap` and `BTreeSet` instances. They hold a few entries. The compiler copied the B-tree node code for each key and value type, and the first entry of a table allocated a node for 11 entries. `BTreeSet::from_iter` in `users::Manager::add_group` reached the standard stable sort, which reserves 4,104 bytes of stack for its scratch buffer on `thumbv7em-none-eabihf`.

[Decision 0069](0069-compact-file-system-registries.md) replaced the same structure in the file system registries with sorted vectors.

## Decision

- Guard the task table and the spawner table with `embassy_sync::blocking_mutex::Mutex<CriticalSectionRawMutex, RefCell<_>>`. The functions that only took the lock are synchronous: the property, environment, signal, relationship and authority functions, `spawn_on`, `spawn_send`, `spawn_on_executor` and `get_spawner`. `spawn` stays `async` to find the local spawner, and `try_get_current_task_identifier` stays `async` to read the waker.
- The critical section is the one that the board supplies to `critical-section`. It is sound on every target: on a multi-core board it also excludes the other cores, and on a host it is a process-wide lock. Code inside it never awaits and never calls back into the manager. The spawn path allocates the task name and result signal before it enters the critical section. Inside it, registration can grow the task table and clones the parent's environment. The spawn path searches for a free slot, can allocate slot storage and boxes the task future. A registration error can release the name and the copied environment inside the critical section. The caller drops unused captures and metadata removed on rollback after the critical section. The executor receives the token after the critical section. `send_signal` queues the signal in the critical section and wakes the task after the critical section ends. See [decision 0357](0357-wait-for-window-event-and-signal-wakeup.md).
- Keep the task table, the spawner table and the users, groups and group members in vectors sorted by identifier and find entries by binary search. `Metadata` stores its `TaskIdentifier` inline, which fits in existing padding on 32-bit targets (56 bytes total, unchanged) and lets current-task lookup scan the task table instead of a second map. Build a group member set with binary-search insertion (`Set::insert`), which avoids linking `core::slice::sort` and its scratch stack. Keep the `users` table helper local to `subsystems/users` instead of adding a `shared` (and `log`) dependency to `users` and `task`.
- Use sorted vectors inside the synchronous users manager lock from [decision 0352](0352-synchronous-path-resolution.md). The public `get_user_groups` method returns a `Vec` in ascending order since 26 December 2026 ([Core #1564](https://github.com/xila-project/core/issues/1564)). Before, it returned a `BTreeSet`.

## Impact on the design priorities

Measured on 2026-12-07 with the size probe in `tools/size_probe` (`mise run size:probe`, target `thumbv7em-none-eabihf`, profile `release-embedded`), Rust 1.97.0 and the pinned Clang 22.1.8. The baseline for the original branch is Core `43cd63f0` (identical probe inputs to `1054779a`) with one added `users::Manager::add_group` call in the probe so that the users insert path is linked. Type and future sizes come from `-Zprint-type-sizes` on `nightly-2026-10-12` for `thumbv7em-none-eabihf` (`release-embedded`). No number comes from hardware.

- RAM:
  - Static RAM (`.data` + `.bss`): `default` dropped from 172 to 140 bytes (-32 bytes); `graphics` dropped from 1,252 to 1,220 bytes (-32 bytes). `task::Manager` shrank from 104 to 72 bytes.
  - Future RAM on `thumbv7em-none-eabihf`: `Manager::spawn` for `executable::execute_inner` shrank from 1,072 to 688 bytes (-384 bytes); `Manager::spawn_on` became synchronous (704 to 0 bytes); the task future built by `Manager::enqueue` shrank from 720 to 672 bytes (-48 bytes).
  - Heap RAM per table on 32-bit targets: `Metadata` stays 56 bytes (with `identifier` in existing padding), spawner entries take 16 bytes, users 32 bytes, groups 28 bytes, and group members 2 bytes each (0 bytes allocated for an empty group). For 12 tasks, the task and slot tables drop from 2,268 bytes (`BTreeMap` leaf and internal nodes for both maps) to 896 bytes at 16-entry vector capacity (-1,372 bytes).
  - Stack RAM: removing `BTreeSet::from_iter` and `core::slice::sort` removes the 4,104-byte stack frame of `driftsort_main` in `users::Manager::add_group`.
- Flash memory:
  - With `add_group` in the probe (`default`): `.text` dropped from 188,316 to 172,812 bytes (-15,504), `.rodata` from 5,412 to 5,404 bytes (-8), `.data` from 152 to 120 bytes (-32), total flash from 193,880 to 178,336 bytes (**-15,544 bytes**).
  - With `add_group` in the probe (`graphics`): `.text` dropped from 681,212 to 665,212 bytes (-16,000), `.data` from 240 to 208 bytes (-32), total flash from 783,020 to 766,988 bytes (**-16,032 bytes**).
  - Without `add_group` in the probe (`default`, local `1054779a` before vs after): total flash dropped from 188,168 to 177,472 bytes (-10,696 bytes). Adding `add_group` now costs 864 bytes of flash instead of 5,712 bytes.
  - In the original size probe, linked `alloc::collections::btree` symbols dropped from 6,994 bytes (55 symbols) to 0 bytes; `core::slice::sort` symbols dropped from 2,588 bytes (9 symbols) to 0 bytes; `task::manager` symbols (excluding B-tree and the network mount task body) dropped from 5,684 to 4,308 bytes (-1,376 bytes); `Manager::register_inner` dropped from 1,734 to 516 bytes; `Manager::unregister` dropped from 732 to 156 bytes. At that time, callers of `get_user_groups` could still link B-tree code.
- CPU time: lookups scan or bisect a few entries instead of walking B-tree nodes. Insertion and removal move later entries. Native process calls (`xila_process_parent_id` and `xila_env_*`) run directly without coroutine suspension. Not timed.
- Security and stability: a table operation runs with interrupts masked on single-core boards and with the cross-core lock on multi-core boards. The hold time depends on the number of table entries, the size of copied data and the cost of allocations and releases. Interrupt latency on a board was not measured. A reentrant call into the manager from inside the critical section panics on the `RefCell` instead of deadlocking; `sample_metrics` returns `Busy` in that case. Task isolation, generation-checked `TaskAuthority`, granted-identity provenance and root-adoption rules are unchanged.
- Maintainability: Core callers remove `.await` expressions across subsystems, libraries, tests and fuzz targets. Callers in Applications and Platforms must remove `.await` from these functions (breaking change, allowed before 1.0).

### Size probe after the merge

Measured on 2026-12-08 with the same target, profile and toolchain. The
before values come from the baseline on Core `fd0b1bb5`. The updated probe
retains the `add_group` call.

| Features | Flash before (bytes) | Flash after (bytes) | Static RAM before (bytes) | Static RAM after (bytes) |
| --- | ---: | ---: | ---: | ---: |
| `default` | 183,980 | 174,196 | 172 | 140 |
| `graphics` | 727,716 | 717,276 | 1,252 | 1,220 |

## Alternatives that were rejected

A lock-free read path through the per-core cell of the `crash` feature for the current task would keep two sources of truth for the identity of a task, cannot distinguish independent `task::Manager` instances (see [Decision 0017](0017-explicit-managers.md)), and would add static RAM even when `crash` is disabled. Keeping the `async` signatures with a blocking lock would keep the state machines, which the compiler builds from the signatures. Using `slice::sort_unstable` in `Set::from_slice` removed the 4 KiB stack frame but still linked 2,242 bytes of `ipnsort` and `quicksort` code; binary-search insertion links 0 bytes of `core::slice::sort`. Indexing the task table by executor slot would need a map from task identifiers to slots, because adopted root tasks and registered tasks have no slot. Fixed-capacity tables reserve RAM for the maximum number of entries at all times.

## Consequences

A future that held the task table across an await would now block other cores and, on a single-core board, interrupts. Code that needs to wait must release the table first. Insertion keeps the tables sorted, so iteration keeps ascending identifier order. `TaskAuthority::try_user` is removed: `TaskAuthority::user` cannot meet contention that it must report.

## References

- [0017. Pass runtime managers explicitly](0017-explicit-managers.md)
- [0037. Reuse bounded executor task storage](0037-task-storage.md)
- [0066. Make cross-executor task placement explicit](0066-executor-placement.md)
- [0069. Use sorted vectors for small file system registries](0069-compact-file-system-registries.md)
- [0342. Model task synchronization on the host](0342-model-task-synchronization-on-the-host.md)
- [0344. Link a Cortex-M probe to check Core size](0344-link-a-core-size-probe.md)
- [`subsystems/task/README.md`](../../subsystems/task/README.md)
