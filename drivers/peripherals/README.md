# Peripheral device nodes

Enable `adc` for analog inputs. The node accepts version 1 commands. Use
`GET_CAPABILITIES` before a change.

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
