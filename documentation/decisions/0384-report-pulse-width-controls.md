# 0384. Report pulse-width controls

- Status: Proposed
- Date: 2026-12-19
- Source: [Core issue 1181](https://github.com/xila-project/core/issues/1181)
- Review trigger: A board requires an update that its hardware cannot latch.

## Decision

Report atomic pulse-width updates only when the controller can latch the
frequency and duty at the same boundary. A critical section around two
writes does not stop the hardware timer.

Close restores normal polarity and enables the output. If the restore fails,
the next opening tries it again and fails when it cannot restore the output.

## Consequences

A controller without a common latch returns `Unsupported`. The session start
of a peripheral node can fail.
