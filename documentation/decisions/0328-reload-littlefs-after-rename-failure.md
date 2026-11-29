# 0328. Reload LittleFS after a failed rename

- Status: Accepted
- Date: 2026-11-27
- Source: Recorded ([Core #897](https://github.com/xila-project/core/pull/897))
- Crates: `xila-little-fs`
- Review trigger: An upstream LittleFS release fixes stale move state after rename errors.

## Context

A failed rename can leave the pending move in memory inconsistent with committed metadata. The next commit can complete the stale move and remove a file.

## Decision

Block further operations after rename reports an input/output, corruption or no-space error. Wait for open handles to close. Remount from disk before the next operation. Retry recovery if the remount fails.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. Recovery can add mount work after an error. Fault-injection tests verify that a later create preserves the source and destination. Recovery uses the committed move state.

## Alternatives that were rejected

Continue on the same mount or force consistency without reloading its state. Continuing can apply the stale move. A fresh mount reads the committed state.

## Consequences

A close during recovery releases the handle without synchronizing it. A close with unsynchronized data reports an error.

## References

- [Recovery regressions](../../libraries/little_fs/src/power_loss.rs)
- [Rename failure analysis](https://github.com/xila-project/core/issues/889)
