# 0037. Reuse bounded executor task storage

- Status: Accepted
- Date: 2026-11-12
- Source: Recorded ([Pull request 616](https://github.com/xila-project/core/pull/616))
- Crates: `task`
- Review trigger: Peak task occupancy retains too much RAM for a supported board.

## Context

A pool allocated for each spawn retained the task storage even after completion. Executor threads also need to keep local futures on their original thread.

## Decision

Box futures behind one storage type. Reuse slots and grow only at peak occupancy, in chunks of two, up to a configurable limit that defaults to 256 tasks. Keep slot headers alive for stale wakers and timer entries.

## Impact on the design priorities

- RAM: On x86-64, the 1,000-spawn test retained zero additional bytes after warmup. Before the change, each spawn retained 168 bytes. Slots use 96 bytes each.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Freeing a published slot can leave a stale waker with an invalid reference. Separate pools would retain the peak from each kind of task.

## Consequences

The futures are freed after completion. The slots remain allocated according to peak occupancy. Unknown tasks cannot obtain root authority through a task lookup.

## References

- [`subsystems/task/README.md`](../../subsystems/task/README.md)
- [Pull request 898](https://github.com/xila-project/core/pull/898)
