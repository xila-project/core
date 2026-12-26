# Task spawning

`Manager::spawn` keeps its existing signature and accepts non-Send futures.
It selects only registrations for the calling executor. Explicit selection of
another executor returns `InvalidSpawnerIdentifier`; it never transfers an
unconstrained future between executor threads. On desktop and browser targets,
registration also remembers a spawner in thread-local storage for synchronous
`block_on` adapters. Bare-metal bootstrap and synchronous adapters can instead
use `spawn_on` with a caller-owned local `Spawner`. The `run` and `test` macros
do this automatically.

`spawn_on_executor` takes the registration identifier of a specific executor.
The closure, future and result must implement `Send`. The task stays on that
executor until it exits. A platform can use `Manager::with_static_slots` to
keep the scheduler and timer queue links in internal RAM.

`spawn_send` targets any registered executor: an explicit identifier, or the
registration with the fewest live tasks (lowest identifier on ties). It needs
neither an Embassy waker nor a local spawner, so it also works under `block_on`.
Its closure and result must be `Send`; the closure runs on the target executor,
so the future it returns may be `!Send`, as with Embassy's `#[task]` functions
and tokio-util's `spawn_pinned`. The shared manager stores, per registration,
the executor identifier, a live-task counter and Embassy's `SendSpawner`; it
never stores a non-Send `Spawner`.

Both paths share one task storage pool. Embassy allows a finished
`TaskStorage` to be spawned again on a different executor. Claiming atomically
requires a slot that is neither spawned nor run-queued: the executor that ran
the previous future has dropped it and dequeued any pending wake. Later stale
wakers and timer entries cause at most a spurious poll on the slot's current
executor; slots are never freed, so the headers they touch stay valid. A separate `Send` pool would duplicate the poll code and retain
peaks of both kinds of task separately. Embassy requires `Send` on the stored
type only to enqueue through `SendSpawner`, so the private storage future
asserts it: local futures never leave their executor thread, and `spawn_send`
futures cross threads once, before their first poll, holding only the checked
`Send` closure, result signal, manager reference, identifiers and name.

Core's network tests use this: their root and loopback runner live on a
dedicated executor thread, and test-harness tasks start socket tasks there with
`spawn_send`. `mount_interface` still spawns its runner on the calling
executor, so its bootstrap runs on the target executor through `spawn_send`.

`try_get_current_task_identifier` returns `ThreadNotRegistered` for unknown tasks.
The compatible infallible lookup panics instead of granting root authority;
Core's production callers use the fallible lookup. Tasks spawned directly with
an Embassy spawner, `#[embassy_executor::task]` functions and interrupt
executors are unknown, except as a fresh manager's first lookup once any
managed task has been polled in the process (which records Embassy's waker vtable).
An independent manager can adopt its first managed Embassy task as root; root
cannot be recreated after exit. `get_current_internal_identifier` now returns
`Result<usize>` and rejects foreign wakers, including `block_on`'s no-op waker.
Embassy 0.10's fallible waker helper is private. A wrapper polled exclusively by
Embassy records the canonical waker vtable; lookups compare it before reading the
public opaque waker data pointer. This also preserves full-width identities:
Embassy's `TaskRef::id` and `SpawnToken::id` truncate pointers to 32 bits on hosts.

All task futures share one boxed, type-erased storage type. Slots grow in chunks
of two, only after existing slots return `Busy`, up to `with_maximum_tasks`'s
limit (default 256, including root). Slots remain allocated because Embassy
requires their headers to outlive stale wakers, timer queue entries and queued
exit polls. Embassy drops each boxed future on completion, then releases its
slot. The live-task mapping is installed before enqueueing, and metadata cleanup
precedes join completion. Active spawner registrations cannot be removed:
`unregister_spawner` returns `AlreadySet` until their task counter reaches zero.

The allocation regression warms the tables and storage, then runs 1,000 sequential
tasks. On x86_64, an equivalent main-branch workload retained 168 bytes per spawn
with three allocations per spawn. Reusable storage uses 96-byte slots and two
allocations per spawn (result signal and boxed future), retaining zero additional
bytes after warmup. Chunk and slot-index allocations occur only as peak occupancy
grows; task table growth and inherited environment variables can add allocations.
Environment inheritance still clones the parent's vector to preserve its API.

The browser yield delay remains 10 ms. Embassy 0.10's wasm pender uses
`Promise.then`, so a continuously self-waking yield can starve rendering, input
and timer macrotasks. Replacing the delay requires a platform macrotask primitive
and browser fairness/latency validation.

# Task table

A blocking mutex with a critical section (`CriticalSectionRawMutex`) guards
the task table and a second one guards the spawner table. No function awaits
while it holds one of them, so the property, signal, environment and spawn
functions are synchronous. Only `spawn` (to find the local spawner) and the
lookup of the current task (to read the waker) are `async`. The critical
section is the one that the platform supplies to `critical-section`, so it
also excludes the other cores of a multi-core board. The spawn path allocates
the task name and result signal before it enters the critical section. Inside
it, the manager clones the inherited environment, claims a slot and boxes the
task future. The executor receives the token after the critical section. On
failure, the caller drops unused captures and any metadata removed on rollback
after the critical section. See
[decision 0354](../../documentation/decisions/0354-synchronous-task-and-account-tables.md).

The task table and the spawner table are vectors sorted by identifier, found by
binary search, as decision 0069 does for the file system registries. A task
records the address of its executor slot, so the lookup of the current task
scans the task table instead of a second table. These tables hold a few
entries; a `BTreeMap` copies its node code for each table and allocates a node
for 11 entries at the first insertion. See
[Core #1083](https://github.com/xila-project/core/issues/1083).

# Activity metrics

The opt-in `metrics` feature (`xila/task_metrics`) times every poll of a
managed task with a monotonic clock: the operating system's on Linux, macOS
and Windows (lock-free, nanosecond resolution), and Embassy's elsewhere, the
one each platform already provides for `sleep`, so it works under `no_std` on
every target. Each task records its poll count, busy time and longest poll;
each executor (a core or an operating system thread) records its busy time,
plus its idle time when the platform reports it. Pass mutable slices of
`ExecutorMetricsSlot` and `TaskMetrics` to `Manager::sample_metrics`. The
sampler fills the available space and returns the total counts and a monotonic
timestamp. A count larger than the corresponding slice length means that
records were omitted. Call `ExecutorMetricsSlot::metrics` on each filled
executor slot to read its counters. Applications compute CPU shares from
differences between samples. If a reader encounters contention, it can return
`MetricsError::Busy`. Discard the partial sample and try again later. Without
the feature, the sampler returns `MetricsError::Unavailable` and the platform
hook only runs its closure.

A runtime can report the memory that it owns for a task with
`Manager::report_runtime_memory`, passing a `RuntimeMemory` with a
`RuntimeMemoryKind` and a byte count. The report is stored inline in the task
metadata (no allocation for each task) and appears in
`TaskMetrics::runtime_memory`. Dropping the returned `RuntimeMemoryGuard`
restores the previous report if the same task registration is still active.
`executable` reports the usable stack size of native programs with
`RuntimeMemoryKind::NativeStack` when its `metrics` feature is enabled (which
`xila/task_metrics` enables). Without the `metrics` feature,
`report_runtime_memory` does nothing and returns a zero-sized guard.

Busy time is wall-clock time inside polls, not processor time: on hosts, time
a thread is descheduled or blocked during a poll counts as busy. On hosts the
metrics clock counts from its own first read, not from `embassy_time::Instant`'s
origin, so compare metrics timestamps only with each other.

Without cross-origin isolation, browsers coarsen `performance.now()` to
about 100 microseconds, so most short polls measure zero. Interrupt handlers
that run during a poll count as busy time. If a task drives another executor
during a poll, the nested polls count as busy time for both executors.

Growing the slot table allocates task counters beside the new slots. Polling
and reusing an existing slot need no additional allocation for metrics. Use
`'static` executors with metrics. The counter table uses executor addresses as
keys and keeps the counters for the life of the program. A new executor at a
freed address inherits the old counters, including whether the executor
reports idle time.

The executor writes its counters and the task counters during a poll. The
spawning thread calls `reset()` after it claims a slot. The claim orders the
reset after the previous task's last poll. Readers use a sequence lock built
from 32-bit atomic loads and stores, which works on targets without
compare-and-swap or 64-bit atomics (Cortex-M, ESP32 and ESP32-C3). Readers retry
outside critical sections up to a fixed limit. Sample from task or thread
context.

Writers read the clock inside the write section, which keeps readers from
extrapolating a finished period on one core and on x86. On weakly ordered
multi-core targets (AArch64, RISC-V), fences do not order a system-register
clock read after a store, so a reader on another core can still extrapolate a
period in progress by up to the writer's store latency. Executor busy time,
idle time and timestamps never decrease because readers clamp each sample to
a per-executor high-water mark, updated with plain loads and stores in a short
critical section.

Executor busy time is the sum of its task polls and needs no platform code.
To measure idle time, executor loops create the hook on the executor's thread
before the loop and wrap their wait for work. Once the hook exists the
executor reports idle time, starting at 0; without it, idle time is `None`.
The hook is created from the executor's `Spawner` and is `!Send`, so it stays
on the executor's thread, the counters' only writer:

```rust,ignore
let activity = task::metrics::ExecutorActivity::new(executor.spawner());
loop {
    unsafe { executor.poll() };
    activity.measure_idle(|| cortex_m::asm::wfe());
}
```

When a wait spans callbacks, call `begin_idle()` after the executor polls.
Keep the returned guard on the executor's thread and drop it before the next
poll. Snapshots include idle time while the guard is active. Each executor
can have only one active guard. A leaked guard leaves the idle interval open
until another measurement period starts. Debug builds detect nested guards
and managed task polls that start during an idle interval.

For a monitoring application such as Activity, compute every difference with
`saturating_sub`:

- Match executors between snapshots by `executor`, not by `spawner`.
- Core load is `1 − Δidle / Δtimestamp` when idle time is reported, and
  `Δbusy / Δtimestamp` otherwise, using the executor's own `timestamp_nanoseconds`.
  Clamp it to `[0, 1]`: each counter is converted to nanoseconds separately,
  rounding down, so with a clock rate that does not divide one billion, such as
  32,768 Hz, `Δidle` can exceed `Δtimestamp` by 1 ns over the same ticks, and
  cross-core extrapolation can add a little more.
- A task's share is `Δbusy / Δtimestamp` with the snapshot timestamp. Busy time
  is added when a poll ends, so a long poll counts entirely in the window where
  it ends. Group tasks by `executor` and, when one executor's shares sum above
  1, divide them by that sum instead of clamping each task.
- Adopted tasks have no counters, report `spawner == usize::MAX` and no
  `executor`.

The remainder, elapsed time minus busy and idle time, is executor bookkeeping
and, on hosts, time the thread was descheduled outside polls. Core's test
executor uses the hook. The Linux-only `profiling` feature is unchanged; it
adds per-thread CPU clocks, allocation attribution and finished-task history
for recordings, and both features can be enabled together.

# Poll limit in the tests

`#[task::test]` fails when one poll of a task uses more processor time than
`task::test_executor::DEFAULT_POLL_LIMIT`. The message gives the time and the
function that made the task. The limit applies to each task that
`Manager::spawn` and `Manager::spawn_on` start, on all executors of the test.

A test that must make a longer poll sets a higher limit with a reason:

```rust,ignore
task::test_executor::raise_poll_limit(
    Duration::from_secs(5),
    "the test compresses a full image in one call",
);
```

- The clock is `CLOCK_THREAD_CPUTIME_ID`, so only Linux hosts have the limit.
  Other processes do not add to the time.
- The value is for the test computer and a build without optimization. A board
  can need much more time for the same poll.
- A poll that sleeps, or that waits for an erase of flash memory, uses no
  processor time. The limit does not find it.
- `task::block_on` is a busy loop. If it waits for another thread, the complete
  wait counts, and the load of the computer changes the time. Use `await` in the
  test.
- The time of some work is random, for example the generation of an RSA key. A
  higher limit does not help: do this work in another thread and join it.
- A poll that never ends does not reach the check at its end. `cargo nextest`
  stops such a test after 5 minutes (`.config/nextest.toml`).

If the environment variable `XILA_TEST_POLL_TIMES` names a file, each test adds
the time of its longest poll to it, in microseconds. The jobs `Host` and `Host
coverage` print the longest ones.

`XILA_TEST_POLL_LIMIT_OFF` removes the limit. The coverage task sets it, because
instrumented code has other times.

The code is in the `test_harness` feature, so a firmware does not contain it.

# Executor watchdog

The opt-in `watchdog` feature resets a board whose executor stalls, for
example on a task that never yields. Each platform executor loop wraps every
poll with `task::watchdog::ExecutorHeartbeat`. Without the feature, the
heartbeat is a zero-sized type that only calls the poll, so platforms call it
unconditionally:

```rust,ignore
let heartbeat = task::watchdog::ExecutorHeartbeat::new(executor.spawner());
loop {
    heartbeat.poll(|| unsafe { executor.poll() });
    wait_for_work();
}
```

The board spawns `task::watchdog::supervise(controller, timeout)` once, with
its `peripherals::watchdog::WatchdogController`. Every quarter of the timeout,
the supervisor checks the executors. It withholds the feed when any executor
stays in the same pass for three consecutive check intervals. It counts
these intervals separately for each executor. At most four executors are
supervised.
`task::watchdog::status` reports the timeout, the feeds and whether the last
check found a stalled executor; `drivers_peripherals::watchdog` exposes it
read-only as `/devices/watchdog`.

## Design decisions

- [0002. Map early Rust tasks to host threads](../../documentation/decisions/0002-host-thread-per-task.md)
- [0004. Associate running tasks with user and group identities](../../documentation/decisions/0004-task-identity.md)
- [0007. Keep subsystem managers in process-wide singletons](../../documentation/decisions/0007-manager-singletons.md)
- [0010. Accumulate cooperative task signals](../../documentation/decisions/0010-task-signals.md)
- [0012. Run Core tasks on a cooperative async executor](../../documentation/decisions/0012-cooperative-task-runtime.md)
- [0015. Wake window consumers when events arrive](../../documentation/decisions/0015-window-wakeup.md)
- [0017. Pass runtime managers explicitly](../../documentation/decisions/0017-explicit-managers.md)
- [0020. Authorize shared state through application identities](../../documentation/decisions/0020-application-identity.md)
- [0025. Bind descriptor metadata changes to the opening task](../../documentation/decisions/0025-descriptor-authority.md)
- [0029. Separate monotonic time from adjustable UTC](../../documentation/decisions/0029-clock-domains.md)
- [0032. Use user and group permissions for application state](../../documentation/decisions/0032-posix-applications.md)
- [0036. Separate shutdown from hardware power control](../../documentation/decisions/0036-system-lifecycle.md)
- [0037. Reuse bounded executor task storage](../../documentation/decisions/0037-task-storage.md)
- [0048. Treat native code as trusted in Core](../../documentation/decisions/0048-native-trust.md)
- [0050. Make task activity metrics optional and portable](../../documentation/decisions/0050-task-metrics.md)
- [0051. Yield to browser tasks when a managed task yields](../../documentation/decisions/0051-browser-yield.md)
- [0054. Use a monotonic microsecond clock for browser timers](../../documentation/decisions/0054-browser-time.md)
- [0057. Retain granted identity provenance through task descendants](../../documentation/decisions/0057-granted-task-identity.md)
- [0064. Keep time zone policy separate from UTC clocks](../../documentation/decisions/0064-local-time-configuration.md)
- [0066. Make cross-executor task placement explicit](../../documentation/decisions/0066-executor-placement.md)
- [0068. Capture crash reports without allocating](../../documentation/decisions/0068-retained-crash-report.md)
- [0072. Use the shared error paths and standard conversions](../../documentation/decisions/0072-d3-canonical-error-types.md)
- [0073. Resolve the default task test path at the call site](../../documentation/decisions/0073-d4-task-test-path.md)
- [0351. Supervise the executors with a hardware watchdog](../../documentation/decisions/0351-supervise-executors-with-a-hardware-watchdog.md)
- [0457. Limit the processor time of one poll in the tests](../../documentation/decisions/0457-limit-the-processor-time-of-one-poll-in-the-tests.md)

## Power management

The opt-in `power_management` feature (`xila/power_management`) adds the sleep
policy of the executor idle path in `task::power`. The board crate selects the
feature. The policy starts as `Policy::Disabled` at each boot, and privileged
code enables it with `set_policy`.

A driver holds a `SleepLock` while light sleep would break its work. The guard
is one byte and releases its lock when it is dropped. The idle path of a
platform executor calls `select_idle_state` with the time to the next timer
and the minimum residency of the board. The function returns
`IdleState::LightSleep` only when the policy allows it, no lock is held and
the next timer is far enough. The platform then enters light sleep and calls
`record_light_sleep`. `statistics` reports the number of sleeps, the time
asleep, the lock classes that hold a lock and the last wake reason.

The state uses 24 bytes of static RAM. See
[pull request 1111](https://github.com/xila-project/core/pull/1111) for the
Cortex-M archive measurements. Lock changes and statistics use a critical
section. Drivers can acquire and drop locks in interrupt handlers that can
enter the platform critical section. `select_idle_state` only loads atomics,
so it works with interrupts masked and on targets without compare-and-swap.

Without the feature, `SleepLock` is a zero-sized type, `select_idle_state`
always returns `IdleState::Halt`, and the module adds no code or static data.
Drivers can therefore hold locks without conditional compilation.

The Espressif executor of Platforms calls `select_idle_state` when it is idle.
The module does not count idle executors: a firmware with more than one
executor must leave the policy disabled. See the specification in [pull request 1105](https://github.com/xila-project/core/pull/1105)
and [issue 1096](https://github.com/xila-project/core/issues/1096).

## Process control

Enable `process_control` to enumerate registered tasks with
`Manager::next_task` and send checked signals with `TaskAuthority::send_signal`.
The target handle stays bound to its registration. Only the task owner or
root can send a checked signal.

`TaskAuthority::stop` queues Termination. After one second it queues Kill
if the same task is still registered. A program must check for signals to
respond to either request. Use `Manager::termination_requested` to check
for Interrupt, Termination or Kill without consuming the signal.

## Terminal interrupts

Enable `terminal_interrupt` for terminal control. Pass the generation from
`TaskAuthority::generation` to `SET_FOREGROUND_TASK`. Pass zero to clear it.
The driver calls `Manager::foreground_task` with the control context. Only
the owner or root can select a task. Call `ForegroundTask::interrupt` from
a task when the terminal receives Control+C in canonical mode.

A shell selects itself. Each pipeline stage calls `follow_parent_interrupts`.
An executable can opt in through `Launch::with_parent_interrupts`. A background
job does neither. Signals are cooperative.
