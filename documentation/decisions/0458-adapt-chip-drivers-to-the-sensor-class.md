# 0458. Adapt chip drivers to the sensor class

- Status: Proposed
- Date: 2026-12-26
- Source: Recorded ([Core #1323](https://github.com/xila-project/core/issues/1323))
- Crates: `xila-drivers-peripherals`
- Related: [0389. Read one sensor quantity at a time](0389-read-one-sensor-quantity.md), [0419. Stop a sensor after the last close](0419-stop-a-sensor-after-the-last-close.md)
- Review trigger: A board has another chip, or the floating point code of the BME280 does not fit a board.

## Context

The sensor class needs chip drivers, first one environmental chip. A read of
the class does not wait, and a driver gets no timer.

## Decision

Use one `embedded-hal` driver crate for each chip. Each chip has a Cargo
feature that is off by default.

| Chip | Feature | Crate |
| --- | --- | --- |
| Bosch BME280 | `bme280-environmental-sensor` | `bme280-multibus` 0.5.0 |

The BME280 converts continuously with a standby time of 1000 ms. It does not
implement `stop`. A read copies the last result, so it never returns `Busy`.
The data sheet (BST-BME280-DS001, revision 1.24) gives 3.6 uA at 1 Hz for the
three quantities. It was not measured. The data sheet also permits the chip to
ignore its `config` register in normal mode, so the driver writes it in sleep
mode first. After a reset, the driver reads the calibration only when
`im_update` is clear.

## Alternatives that were rejected

The data comes from crates.io and from the source of each crate, on
2026-12-26.

| Crate | Reason |
| --- | --- |
| `bme280-rs` 0.4.1 | It reads `dig_H4` and `dig_H5` without their sign, so a chip with a negative coefficient gives a wrong humidity and no error. |
| `bme280` 0.5.1 | It calculates in floating point. Its read starts a conversion and waits for 40 ms. |
| `edrv-bme280` 0.1.1 | It reads the humidity calibration from the wrong registers. Its read waits. |
| `bme68x` 0.2.0 | Integer results, but the BME680 has no continuous mode, so each read starts a conversion that the driver cannot report. |

- A `stop` for the BME280. It saves some microamperes, adds flash memory and
  makes each first read return `Busy`.
- A standby time of 125 ms for the BME280. The formula of the data sheet
  gives about 26 uA.

## Impact on the design priorities

On 2026-12-26 a link probe used Rust 1.100.0, size optimization `z`, one code
generation unit and link-time optimization. It calls the driver through
`Sensor` with a bus that does nothing. The values are the difference from the
same probe without a driver, in bytes of `.text` and `.rodata`.

| Driver | `thumbv7em-none-eabihf` (with floating point unit) | `riscv32imc-unknown-none-elf` (without) | Size of the driver value |
| --- | ---: | ---: | ---: |
| BME280 | 3552 | 7026 | 40 |

On `riscv32imc` the BME280 image holds 3184 bytes of software floating point
and 1090 bytes of 64-bit division. The crate calculates the pressure with
64-bit integers. A firmware that already has these functions does not pay for
them again. The size of the driver value has no bus and no delay in it, because
both are empty in the probe. The driver has no static data. It counts time in
32-bit microseconds, because a count in milliseconds needs a 64-bit division. Stack use and processor time were not measured. With the
features off, the probe with the sensor class has the same sizes as before this
change.

## Consequences

- The BME280 also uses power when no program holds the node open.
- `bme280-multibus` had its last release on 2024-01-10. It also needs
  `embedded-hal` 0.2.7 and `embedded-hal-async`, which were already in the lock
  file. Its test for a skipped temperature or pressure compares with a wrong
  constant. The test for the humidity finds a chip that restarted.
- No driver was run on a board.
