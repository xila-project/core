# 0378. Check the owner before signaling a task

- Status: Accepted
- Date: 2026-12-18
- Issue: [Applications #527](https://github.com/xila-project/applications/issues/527)
- Related: [0010. Accumulate cooperative task signals](0010-task-signals.md)

## Context

The shell and Activity need to stop a task on behalf of the current user.
A task can exit and its numeric identifier can be reused during a stop request.

## Decision

Use the task handle from the registry to identify the target. For every
signal, resolve the caller from the executor waker. Check both registrations
and the owner while holding the task table lock. Allow the owner and root to
send the signal. The shutdown supervisor keeps its trusted signal entry point.

Send Termination first. Queue Kill after a one-second grace period if the
same target is still registered. Both signals remain cooperative. Treat any
pending stop signal as a stop request, even if another signal is pending.

The `process_control` feature includes the checked delivery and task
enumeration APIs. Both APIs reuse the task table and its generation counter.
They add no permanent task or manager state.

## Consequences

The caller can report when the target has exited or was sent Kill. A task
that does not check signals can keep running. [Core #484](https://github.com/xila-project/core/issues/484)
tracks preemption.
