# 0384. Report pulse-width controls

- Status: Proposed
- Date: 2026-12-19
- Source: [Core issue 1181](https://github.com/xila-project/core/issues/1181)
- Review trigger: A board requires an update that its hardware cannot latch.

## Decision

Report atomic pulse-width updates only when the controller can latch the
frequency and duty at the same boundary. A critical section around two
writes does not stop the hardware timer.

Close does not change the levels that the output drives. No descriptor stays
open to stop an actuator that a close starts.

- A disabled output stays disabled and keeps its polarity. The inactive level
  follows the polarity, so a polarity change alone can start an active-low load.
- An enabled, inverted output returns to normal polarity with the duty
  `maximum - duty`, which drives the same levels.

If the restore fails, the adapter puts the old duty back. The next opening tries
the restore again and fails when it cannot restore the polarity.

## Consequences

A controller without a common latch returns `Unsupported`. The session start
of a peripheral node can fail.

The next opening can find the output disabled. It must enable the output before
a duty write has an effect. The duty and polarity writes of the restore are not
latched together, so the output can differ for a short time.
