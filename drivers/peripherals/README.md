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

Close does not change the output. The output keeps its polarity, duty and
enable state, so it can stay inverted, disabled or both. A program cannot read
the switches. After each opening, send `SET_INVERTED` and `SET_ENABLED` before
you rely on the polarity and the enable state.

A read returns the last duty that this node set, or 0 if it set none. The mount
does not read the duty that the hardware holds.

`APPLY` latches raw duty and frequency together. A controller without this
hardware operation returns `Unsupported`. A shared timer number identifies
outputs on the same controller that share frequency.

## Sensors

Enable `sensor` to use `SensorHandle`. With the default `vfs` feature,
`mount_sensor` creates one node per sensor at `/devices/sensors/<name>`.
The feature enables the contract in `xila-device` and the `Sensor` trait in
`xila-peripherals`. The `mock` feature of `xila-peripherals` provides
`SensorMock`. It reads a table of fixed values and advances its simulated
clock by one second per sample.

Open the node for reading. Use `GET_CAPABILITIES` with a version 1
`QuantityAbi` for each quantity of interest. Set the reserved byte to zero.
`SELECT_QUANTITY` returns the same information and selects the quantity.
Both commands report the unit, divisor and sampling limits in millihertz.
A zero minimum permits sampling on demand. The commands do not set the rate.
An unsupported quantity returns `Unsupported` and leaves the selection intact.

| Quantity | Unit | Divisor |
| --- | --- | --- |
| Temperature | Degree Celsius | 1000 |
| Relative humidity | Percent | 1000 |
| Pressure | Pascal | 1000 |
| Acceleration on X, Y or Z | Metre per second squared | 1000 |
| Angular velocity about X, Y or Z | Radian per second | 1000 |

A read copies one 16-byte record into the caller's buffer. See
[`device::sensor`](../../devices/src/sensor.rs) for byte offsets.
A short buffer returns `InvalidArgument` before sampling. A read before
selection returns `InvalidState`. A conversion in progress returns
`WouldBlock` and the caller decides when to read again. A disconnected sensor
returns `DeviceUnavailable`.
Writes return `Unsupported`.

A second open returns `ResourceBusy`. Duplicates share the selection.
After the last close, the next opening starts without a selection.
