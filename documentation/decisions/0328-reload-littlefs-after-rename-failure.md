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

Fault injection on the host (Rust 1.97.0) reproduced the bug on `main`
(`829ad69b`) during the review of Core #878: after one failed rename followed by
one later create, the source file was lost at 27 of 69 fault points, and in a
randomised sweep 234,615 of 673,224 rename-plus-follow-up runs ended with a tree
that differs from a fresh mount of the same image (Core #889, 2026-11-26). On
Core `af77eab8`, one read fault at read 30 of 93 made the next create remove
both the source and an unrelated file, while a fresh mount of the image taken
just after the failed rename preserved both files. The fix passed 79
`xila-little-fs` tests including two new power-loss regressions (Core #897,
merged 2026-11-27). RAM, flash memory and processor time of the recovery were
not measured. Recovery can add mount work after an error. Recovery uses the
committed move state.

## Alternatives that were rejected

Continue on the same mount or force consistency without reloading its state
(for example with `lfs_fs_forceconsistency`). Continuing can apply the stale
move. A fresh mount reads the committed state (Core #889). Updating the vendored
copy was not possible: LittleFS v2.11.3 is the latest release, upstream master
has no commits after that tag, and upstream issue littlefs-project/littlefs#1229
covers the same move-state failure (Core #889).

## Consequences

A close during recovery releases the handle without synchronizing it. A close with unsynchronized data reports an error.

## References

- [Recovery implementation](https://github.com/xila-project/core/pull/897)
- [Recovery regressions](../../libraries/little_fs/src/power_loss.rs)
- [Rename failure analysis and fault-injection counts](https://github.com/xila-project/core/issues/889)
- [Upstream LittleFS issue](https://github.com/littlefs-project/littlefs/issues/1229)
