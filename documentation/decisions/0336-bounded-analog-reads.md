# 0336. Bound analog reads and report output controls

- Status: Proposed
- Date: 2026-12-15
- Source: [Core issue 1181](https://github.com/xila-project/core/issues/1181)
- Review trigger: A board requires timed acquisition across multiple inputs.

## Decision

Use the caller's buffer for repeated conversions. Limit each read to 16
samples to bound the time on the executor. Keep one conversion per read
unless the caller enables batching. Controllers with a queue notify the
existing readiness hub. A reservation lasts at most one opening.

Report atomic pulse-width updates only when the controller can latch the
frequency and duty at the same boundary. A critical section around two
writes does not stop the hardware timer.

## Consequences

The adapter needs no sample queue or task. The optional batch limit takes
one byte before alignment. Conversion intervals depend on the controller.
A software queue would need storage and a producer even on one-shot boards.
