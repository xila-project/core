# Peripheral device nodes

Enable `adc` for analog inputs and `pwm` for pulse-width modulation.
Both nodes accept version 1 commands. Use `GET_CAPABILITIES` before a change.

## Analog inputs

`CONFIGURE` changes the resolution, reference voltage or attenuation together.
Use zero to retain the resolution or reference. Use `KEEP_ATTENUATION` to
retain the attenuation. `GET_INFO` reports the resolution and fixed reference.
`READ_MILLIVOLTS` can also use controller calibration without a fixed
reference. `GET_CAPABILITIES` sets `MILLIVOLTS` when the command works.

`RESERVE_CHANNEL` selects and holds one channel. A conflicting selection or
another reservation returns `ResourceBusy`. `RELEASE_CHANNEL` or close releases
the claim. Each opening starts on channel zero with the initial converter settings.

A read returns one little-endian 16-bit code. Enable `buffered-sampling` and
use `SET_SAMPLING` to read up to 16 consecutive codes per call. Close resets
the limit to one. The caller supplies the buffer. A short buffer or a later
conversion error ends the batch after the last complete sample. An empty
queue returns `WouldBlock`. The next read reports a deferred conversion error.
A queued source signals readiness on arrival. One-shot sources take successive
conversions on demand without a sampling clock.

## Pulse-width modulation

`SET_ENABLED` disables or restores the output without discarding duty.
`SET_INVERTED` selects active-low polarity. The inactive level follows polarity.
Both switches are write-only.

Close does not change the levels that the output drives. An enabled, inverted
output returns to normal polarity with the duty `maximum - duty`. The two writes
are not latched together, so the output can differ for a short time. A disabled
output stays disabled and keeps its polarity, because the inactive level follows
the polarity. The next opening must send `SET_ENABLED` to start it. If the
polarity restore fails, the next opening tries it again and fails when the
restore fails.
`APPLY` latches raw duty and frequency together. A controller without this
hardware operation returns `Unsupported`. A shared timer number identifies
outputs on the same controller that share frequency.
