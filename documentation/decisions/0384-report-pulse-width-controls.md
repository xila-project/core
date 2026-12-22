# 0384. Report pulse-width controls

- Status: Accepted
- Date: 2026-12-19
- Source: [Core issue 1181](https://github.com/xila-project/core/issues/1181)
- Review trigger: A board requires an update that its hardware cannot latch, or a program must read the switches.

## Decision

Report atomic pulse-width updates only when the controller can latch the
frequency and duty at the same boundary. A critical section around two
writes does not stop the hardware timer.

Close does not change the output. The adapter writes no duty, polarity or
enable state. A disabled output stays disabled, and an inverted output stays
inverted. No descriptor stays open to stop an actuator that a change at close
starts.

The switches are write-only, so a program cannot read the state that an earlier
opening left. Each opening must send `SET_INVERTED` and `SET_ENABLED` before it
relies on the polarity and the enable state.

## Rejected alternative: restore normal polarity at close

The adapter gave an enabled, inverted output the duty `maximum - duty` and then
normal polarity, which drives the same duty ratio. We rejected this for these
reasons:

- The controller contract cannot latch these two writes. Between them, the
  output drives the complement of the intended duty ratio. At duty 0 or at the
  maximum, it takes the opposite constant level. An active-low load that is off
  is then fully on.
- On a controller that latches the duty at the end of the period and the
  polarity at once, this lasts up to one period, which is 20 ms at 50 Hz.
- A disabled output keeps its polarity, because its inactive level follows the
  polarity. The restore therefore gave the next opening no guarantee.
- The restore needed session hooks, a path for a failed restore and a fallible
  session start. Their removal saves 480 bytes (`buffered-sampling` on) to 488
  bytes (off) of flash memory on the Nano 33 BLE firmware (measured on
  2026-12-20). Static RAM does not change.

## Consequences

A controller without a common latch returns `Unsupported`.

The next opening can find the output inverted, disabled or both. A program that
sends only `SET_ENABLED` and then writes a duty for normal polarity can drive the
complement.
