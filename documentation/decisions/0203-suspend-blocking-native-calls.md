# 0203. Suspend blocking native calls on stackful coroutines

- Status: Accepted
- Date: 2026-11-12
- Source: Recorded ([Core #612](https://github.com/xila-project/core/pull/612))
- Crates: xila-abi-application, xila-stackful, xila-virtual-file-system
- Review trigger: A supported target cannot suspend blocking calls within its stack budget.

## Context

C functions can wait several calls deep in a synchronous call chain. Busy
polling on an executor can prevent the task that completes the wait from
running.

## Decision

Run native entries in executor-local coroutines. A stackful coroutine has a
separate stack that preserves its call frames while it waits. On supported
targets, use `stackful::suspend_on` to pass pending subsystem work to the
executor.

## Impact on the design priorities

- The default stack has 4 KiB of usable space and a 64-byte guard filled with a
  known pattern. The minimum usable size is 2 KiB.
- Flash use is not measured.
- A pending operation yields to the executor.
  [0211](0211-use-corosensei-for-stack-switches.md) gives later switch
  measurements.
- A guard check detects damage at a switch. The guard cannot prevent a write
  beyond the stack.
- Synchronous callers keep their call chains.

## Alternatives that were rejected

Reject busy polling inside a supported coroutine. Retain the existing fallback
outside a coroutine. Keep a single poll for nonblocking file operations.

## Consequences

Callers must size the stack for their code and interrupt frames. The original
implementation used assembly in Core.
[0211](0211-use-corosensei-for-stack-switches.md) replaces that implementation.

## References

- [Initial coroutine runtime](https://github.com/xila-project/core/pull/612)
- [Native ABI suspension](https://github.com/xila-project/core/pull/691)
- [Coroutine contract](https://github.com/xila-project/core/blob/9192cac4/libraries/stackful/README.md)
