# Peripheral device nodes

Enable `adc` for analog inputs and `pwm` for pulse-width modulation.
Both nodes accept version 1 commands. Use `GET_CAPABILITIES` before a change.

## Mount a node

With the default `vfs` feature, the `mount` method of `DeviceClass` mounts the handle of
a driver in the directory of its class. The name must be one path component.

```rust
AdcHandle::new(controller).mount(virtual_file_system, task, "adc0").await?;
```

`DeviceClass` gives the directory, the group and the permissions of each class. Only root
and the group `sudo` can open the nodes of `human-interface`. `mount_spi_device` and
`mount_real_time_clock` also select the name of the node. `mount_uart` mounts a UART,
which has its own device type.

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

## Addressable LED strips

Enable `led-strip` for `LedStripHandle` at `/devices/led/<name>`. The `mock`
feature of `xila-peripherals` adds `LedStripMock` and `LedStripMockState`. `GET_INFO` (`b'R'`, `0x00`, read) returns version, LED
count, chip type, color order, brightness and bytes per LED. `SET_BRIGHTNESS`
(`0x01`, write) sets the brightness (`0..=255`) for subsequent writes. Writes
carry packed logical bytes (`[R, G, B]` or `[R, G, B, W]`) for the complete
strip; wrong lengths return `InvalidArgument` and change nothing. The driver
owns the single wire frame buffer; the node encodes directly into it with
`((value * brightness) + 127) / 255` and starts transmission without waiting.
A transfer in progress returns `WouldBlock` and `poll` reports `WRITE` when
idle. Reads return `Unsupported`. LEDs keep the last frame after close.
Opening is exclusive (`ResourceBusy` for a second open) and resets brightness
to the default (`DEFAULT_BRIGHTNESS = 16`). At `16`, a full-white RGB LED draws
about `60 * 16 / 255 + 1 = 4.8 mA` (60 LEDs: 286 mA); an RGBW LED draws
`80 * 16 / 255 + 1 = 6.0 mA` (30 LEDs: 181 mA), leaving over 200 mA for the
board on a 500 mA USB 2.0 port. Longer strips need external 5 V.

## Sensors

Enable `sensor` to use `SensorHandle`. Each sensor has one node at
`/devices/sensors/<name>`.
The feature enables the contract in `xila-device` and the `Sensor` trait in
`xila-peripherals`. The `mock` feature of `xila-peripherals` provides
`SensorMock`. It reads a table of fixed values and advances its simulated
clock by one second for each sample.

Open the node for reading. Use `GET_CAPABILITIES` with a version 1
`QuantityAbi` for each quantity of interest. Set the reserved byte to zero.
`SELECT_QUANTITY` returns the same information and selects the quantity.
Both commands report the unit, the decimal exponent and the sampling limits
in millihertz. A zero minimum permits sampling on demand. The commands do not
set the rate. An unknown or absent quantity returns `Unsupported` and leaves
the selection intact.

| Quantity | Unit | Values | Exponent |
| --- | --- | --- | --- |
| Temperature | Degree Celsius | 1 | -3 |
| Relative humidity | Percent | 1 | -3 |
| Pressure | Pascal | 1 | -3 |
| Acceleration | Metre per second squared | X, Y, Z | -6 |
| Angular velocity | Radian per second | X, Y, Z | -6 |

A read copies one 24-byte record into the buffer of the caller. See
[`device::sensor`](../../devices/src/sensor.rs) for byte offsets. A value in
the unit of the quantity is `value * 10^exponent`. A short buffer returns
`InvalidArgument` before sampling. A read before selection returns
`InvalidState`. A disconnected sensor returns `DeviceUnavailable`. Writes
return `Unsupported`.

A read does not wait. When the sensor has no result, the read starts a
conversion if none runs and returns `WouldBlock`. Use `poll` to wait for the
result, then read again. The timestamp gives the age of the result.

A second open returns `ResourceBusy`. Duplicates share the selection. Close
the node between slow samples, so that other applications can use the sensor.
After the last close, the next opening starts without a selection. Without
`Sensor::HAS_STOP`, the sensor gets no call at the last close.

A sensor that converts on its own, without a request for each sample, sets
`Sensor::HAS_STOP` and implements `Sensor::stop`. The node calls `stop` after
the last descriptor closes, also when a program ends without a close. See the
`Sensor` trait for the rules.

### Chip drivers

Each chip driver implements `Sensor`. Each has a Cargo feature that is off by
default and enables `sensor`. Give the driver to `SensorHandle`. No driver has
been run on a board.

| Feature | Chip | Quantities |
| --- | --- | --- |
| `bme280-environmental-sensor` | Bosch BME280, I2C | Temperature, relative humidity, pressure |
| `lsm6dsv16x-motion-sensor` | STMicroelectronics LSM6DSV16X, I2C | Acceleration, angular velocity |

`Bme280Sensor` uses the `bme280-multibus` crate. The constructor waits at
least 12 ms. The chip then converts continuously with a standby time of
1000 ms, also when no program holds the node open. The maximum rate is 0.99 Hz.
The timestamp is the time of the read, so a result can be about 1 s older. The
data sheet gives 3.6 uA at 1 Hz. A value outside -40 to 85 degrees Celsius, 0 to
100 percent or 300 to 1100 hPa is an error. The crate calculates with integers
and returns `f32`, so a target without a floating point unit links software
floating point. The BMP280 has another chip identifier and is refused.

`Lsm6dsv16xSensor` uses the `lsm6dsv16x-rs` crate of the manufacturer. The
ranges are 4 g and 500 degrees per second. Each part starts at the first read
of its quantity and runs at 60 Hz until the last close. The calculation uses
integers only. A value at the end of the range is an error. The axes of one
result can come from two conversions, if a conversion ends during the read.

A start takes up to about 120 ms for the gyroscope, from the data sheet and
AN5763. It was not measured. During a start, a read returns `WouldBlock`, and
`poll` reports the node as readable. A program must sleep, for example for
10 ms, after `WouldBlock`. A start that takes more than 250 ms is an error, and
the next read starts again.

## Power

- `power` enables the system power device adapter. The board controller
  reports its capabilities and handles power off, restart and sleep.
- `power_management` enables `power` and adds the sleep policy, statistics
  and wake commands. The task subsystem owns the policy and statistics.
  The board controller handles wake source selection. With this feature
  off, the five commands return `Unsupported`.

See the [power management documentation](../../documentation/power-management.md)
for the command interface.
