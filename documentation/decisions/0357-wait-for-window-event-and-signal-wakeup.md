# 0357. Wait for window events and wake tasks on signals

- Status: Accepted
- Date: 2026-12-07
- Source: Recorded ([Applications #358](https://github.com/xila-project/applications/issues/358))
- Crates: `graphics`, `task`, `abi_application`
- Review trigger: a waiting guest misses a window event, misses a termination signal, or wakes periodically while idle

## Context

`window_pop_event` returns `End` immediately when a window queue is empty. Applications therefore slept for a fixed interval between checks, waking the processor between 10 and 500 times per second for each idle application and delaying input until the sleep ended.

While a guest waited on a lock, operation, or sleep, the runtime also polled for termination signals every 50 milliseconds because `Manager::send_signal` queued the signal without waking the target task.

## Decision

Add `window_wait_event(window, timeout)` as call `0xf034` in graphics interface version 1.1, keeping compatibility with version 1.0 as [record 0345](0345-stable-graphics-interface.md) specifies:

1. A timeout of zero checks the queue once and returns `Ok` or `End`. `u32::MAX` waits without a time limit; any other value is a wait limit in milliseconds.
2. Provide `graphics::call::register_event_waker` to check the window queue and register a task waker on the window inside one LVGL session, while holding the graphics lock only during that check.
3. Add `task::wait_for_wake(deadline)` to suspend until any registered waker fires or an optional deadline passes, without polling.
4. Make `task::Manager::send_signal` wake the target Embassy task through its recorded waker data and vtable so waiting tasks see termination and interrupt signals immediately.

## Impact on the design priorities

- RAM: zero static RAM growth; no per-window or per-task allocation is added.
- Flash memory: checked by the Cortex-M size probe within the 1,024-byte budget.
- CPU time: an idle waiting task enters no periodic wake loop; events and signals wake it directly.
- Security and stability: checking the queue and registering the waker inside one graphics session prevents missed wakeups without keeping the graphics lock across the wait.
- Maintainability: one waker-based mechanism serves both the native ABI transport and the WebAssembly host in Applications.

## Alternatives that were rejected

- Exposing window events as a file-system or `poll_oneoff` descriptor: requires a descriptor type and table per window, which is larger than the single wait call.
- Keeping periodic polling in the guest library: leaves idle CPU wakeups and adds input latency.

## Consequences

WebAssembly callers that wait on `window_wait_event` still check termination and close conditions after each wakeup because `task::wait_for_wake` does not report which source fired. A native guest waiting without a time limit wakes only on an event, a close request, or a window deletion, because the native application ABI has no signal delivery API yet ([Core #1137](https://github.com/xila-project/core/issues/1137)). Native SDK bindings and C headers declare `ABI_MINOR = 1`.

## References

- [0015. Wake window consumers when events arrive](0015-window-wakeup.md)
- [0345. Freeze the graphics call interface](0345-stable-graphics-interface.md)
- [Applications #358](https://github.com/xila-project/applications/issues/358)
- [Core #1137](https://github.com/xila-project/core/issues/1137)
