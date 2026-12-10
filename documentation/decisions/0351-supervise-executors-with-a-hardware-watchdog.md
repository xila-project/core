# 0351. Supervise the executors with a hardware watchdog

- Status: Accepted
- Date: 2026-12-06
- Source: Recorded ([Core #1088](https://github.com/xila-project/core/issues/1088))
- Crates: `xila-task`, `xila-peripherals`, `xila-device`, `xila-drivers-peripherals`
- Review trigger: A target needs to detect a task that yields but makes no progress, or a board needs more than four executors.

## Context

A task that never yields stalls its executor ([0012](0012-cooperative-task-runtime.md)). The board then freezes until power is removed. Platforms own the executor loops. The Espressif loop does not call the idle hook while work is pending, so an idle hook cannot tell a busy executor from a stalled one. A sleeping executor does not poll, so a rule that requires a pass from every executor in each interval resets an idle board.

## Decision

Each platform executor loop wraps every `poll` with `task::watchdog::ExecutorHeartbeat`. The heartbeat marks the executor busy during the pass and counts the completed passes. One supervisor task (`task::watchdog::supervise`) owns the `peripherals::watchdog::WatchdogController` of the board. It checks the executors every quarter of the timeout. It withholds the feed when any executor stays in the same pass for three consecutive check intervals. It counts these intervals separately for each executor. If its own executor stalls, the supervisor does not run and does not feed.

The `watchdog` Cargo feature of `xila-task` gates the registry and the supervisor. Without it, the heartbeat is a zero-sized type that only calls the poll, so platforms call it unconditionally. The board crate selects the feature and the timeout.

`/devices/watchdog` (`device::watchdog`, kind `b'W'`) is a read-only status node. The board can mount it or leave it out: supervision does not depend on it. Users and applications cannot stop the watchdog or change its timeout at run time. A watchdog that a program can disable stops being a recovery path: a faulty or hostile privileged program could disable it and then hang the board. A run-time timeout change also could not work on the nRF52840, whose WDT cannot be reconfigured until the next reset. The cost is that a user cannot pause the watchdog for a long blocking operation; the board must choose a timeout above four thirds of its longest blocking pass. A longer pass on the supervisor's own executor can still reset the board, and consecutive passes there count together.

## Impact on the design priorities

Measured before the per-executor check counts, on 2026-12-06 with the Core size probe ([0344](0344-link-a-core-size-probe.md)), `thumbv7em-none-eabihf`, `release-embedded`, Rust 1.97.0, with a temporary probe variant that calls the heartbeat around an executor poll and the supervisor with a `dyn` controller:

| Variant | `.text` | `.bss` |
|---|---|---|
| Heartbeat, feature off | 182,604 | 20 |
| Heartbeat and supervisor, feature on | 183,428 | 68 |
| Difference | +824 | +48 |

A separate supervisor probe on the same target and toolchain measured the
per-executor check counts with one heartbeat and a dynamic controller.
Compared with commit `29495652`, the probe gained 220 bytes of `.text`.
The supervisor future grew from 176 to 184 bytes, including padding.
Static RAM stayed at 48 bytes.

- RAM: 48 bytes of static RAM for four executor slots and the status. The supervisor task also keeps the states of the previous check (16 bytes), the counts of consecutive unchanged intervals (4 bytes) and the controller in its future. With the feature off: 0 bytes.
- Flash memory: the original Core probe gained 824 bytes with the feature on. With the feature off, the probe with the heartbeat call is 48 bytes larger than the probe without it; these bytes are the probe's own call to `raw::Executor::poll`, which every platform loop already makes.
- CPU time: two atomic stores per executor pass, and one check of at most four words every quarter of the timeout.
- Security and stability: at the nominal check cadence, polls shorter than three quarters of the timeout do not withhold feeds, even when they overlap on different executors. A sustained stall can take up to seven check intervals to cause a reset.
- Maintainability: one hook per platform executor loop, beside the existing metrics hook.

## Alternatives that were rejected

- Feed from a plain periodic task. It does not detect a stalled second executor.
- Require a pass from every executor in each interval. An idle executor sleeps without passes, so every executor would need a periodic wake-up task.
- Per-task liveness deadlines. They cost RAM for every task and only detect tasks that yield without progress, which do not freeze the board. They stay a possible extension.
- A writable `/devices/watchdog` that feeds, stops or reconfigures the watchdog. See the decision above.

## Consequences

A board that enables the feature must spawn the supervisor and wrap each executor poll. A fifth executor is not supervised. Cancelling the supervisor stops the watchdog where the hardware allows; on the nRF52840 the watchdog keeps running, so a cancelled supervisor leads to a reset.

Long work without a yield can now reset the board. Examples include a CPU-bound native program and a chain of flash operations in one poll. The Platforms hardware test must cover a large file copy, a format and a factory reset.

Writing a `WatchdogReset` crash record at boot is left to the crash persistence work of [Core #900](https://github.com/xila-project/core/issues/900).

## References

- [Core #1088](https://github.com/xila-project/core/issues/1088)
- [`subsystems/task/src/watchdog.rs`](../../subsystems/task/src/watchdog.rs)
- [`libraries/peripherals/src/watchdog.rs`](../../libraries/peripherals/src/watchdog.rs)
- [`devices/src/watchdog.rs`](../../devices/src/watchdog.rs)
- [`drivers/peripherals/src/watchdog.rs`](../../drivers/peripherals/src/watchdog.rs)
- [0012. Run Core tasks on a cooperative async executor](0012-cooperative-task-runtime.md)
