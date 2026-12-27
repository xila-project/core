# 0458. Adapt chip drivers to the sensor class

- Status: Proposed
- Date: 2026-12-26
- Source: Recorded ([Core #1323](https://github.com/xila-project/core/issues/1323))
- Crates: `xila-drivers-peripherals`
- Related: [0389. Read one sensor quantity at a time](0389-read-one-sensor-quantity.md), [0419. Stop a sensor after the last close](0419-stop-a-sensor-after-the-last-close.md)
- Review trigger: The sensor class gets a timer, a board has another chip, or the floating point code of the BME280 does not fit a board.

## Context

The sensor class needs one environmental chip and one motion chip. A read of
the class does not wait, and a driver gets no timer.

## Decision

Use one `embedded-hal` 1.0 driver crate for each chip. Each chip has a Cargo
feature that is off by default.

| Chip | Feature | Crate |
| --- | --- | --- |
| Bosch BME280 | `bme280-environmental-sensor` | `bme280-multibus` 0.5.0 |
| STMicroelectronics LSM6DSV16X | `lsm6dsv16x-motion-sensor` | `lsm6dsv16x-rs` 2.2.0 |

The BME280 converts continuously with a standby time of 1000 ms. It does not
implement `stop`. A read copies the last result, so it never returns `Busy`.
The data sheet (BST-BME280-DS001, revision 1.24) gives 3.6 uA at 1 Hz for the
three quantities. It was not measured. The data sheet also permits the chip to
ignore its `config` register in normal mode, so the driver writes it in sleep
mode first. After a reset, the driver reads the calibration only when
`im_update` is clear.

The LSM6DSV16X implements `stop`, because the gyroscope uses much more power.
`stop` always writes to both parts. Each part starts at the first read of its
quantity. The driver returns `Busy` until the data ready flag of the chip is
set, and the chip hides the flag until its filters settle. A start that takes
more than 250 ms is an error. When all three values are zero, the driver reads
the data rate, because a chip that restarted is off.

The driver cannot report the end of a start. It sets `Sensor::HAS_READINESS`
to false, a new constant. The node then has no readiness, so `xila_poll_wait`
yields after each `poll`.

The driver writes complete registers and not single fields. The setters of the
crate read a register before each write, and made the driver 734 bytes larger
on `thumbv7em` and 780 bytes larger on `riscv32imc`.

## Alternatives that were rejected

The data comes from crates.io and from the source of each crate, on
2026-12-26.

| Crate | Reason |
| --- | --- |
| `bme280-rs` 0.4.1 | It reads `dig_H4` and `dig_H5` without their sign, so a chip with a negative coefficient gives a wrong humidity and no error. |
| `bme280` 0.5.1 | It calculates in floating point. Its read starts a conversion and waits for 40 ms. |
| `edrv-bme280` 0.1.1 | It reads the humidity calibration from the wrong registers. Its read waits. |
| `bme68x` 0.2.0 | Integer results, but the BME680 has no continuous mode, so each read starts a conversion that the driver cannot report. |
| `icm42670` 0.2.0 | It reads each axis in another transaction. The three axes can come from three conversions. |
| `bmi160` 1.1.0 | Integer results and one dependency. The chip accepts a power mode command only after the previous one ends, so `stop` cannot stop both parts in one attempt with certainty. |
| `bmi2` 0.1.2 | The chip needs a configuration file of 8 KB in flash memory. |
| `lsm6dso` 0.2.1 | Floating point results only. |
| `mpu6050` 0.1.6 | `embedded-hal` 0.2 and `nalgebra`. |

- A `stop` for the BME280. It saves some microamperes, adds flash memory and
  makes each first read return `Busy`.
- A standby time of 125 ms for the BME280. The formula of the data sheet
  gives about 26 uA.
- A task in each driver that waits for the start time. It costs a task and RAM
  for a start that occurs one time for each opening.

## Impact on the design priorities

On 2026-12-26 a link probe used Rust 1.100.0, size optimization `z`, one code
generation unit and link-time optimization. It calls the driver through
`Sensor` with a bus that does nothing. The values are the difference from the
same probe without a driver, in bytes of `.text` and `.rodata`.

| Driver | `thumbv7em-none-eabihf` (with floating point unit) | `riscv32imc-unknown-none-elf` (without) | Size of the driver value |
| --- | ---: | ---: | ---: |
| BME280 | 3552 | 7026 | 40 |
| LSM6DSV16X | 1994 | 2000 | 20 |

On `riscv32imc` the BME280 image holds 3184 bytes of software floating point
and 1090 bytes of 64-bit division. The crate calculates the pressure with
64-bit integers. A firmware that already has these functions does not pay for
them again. The size of the driver value has no bus and no delay in it, because
both are empty in the probe. Neither driver has static data. The drivers count
time in 32-bit microseconds, because a count in milliseconds added 954 bytes of
64-bit division. Stack use and processor time were not measured. With the
features off, the probe with the sensor class has the same sizes as before this
change.

## Consequences

- A program must sleep after `WouldBlock` during a start of the LSM6DSV16X.
  Without a sleep, it uses processor time.
- The LSM6DSV16X can give axes from two conversions, when a conversion ends
  during the read.
- The BME280 also uses power when no program holds the node open.
- `bme280-multibus` had its last release on 2024-01-10. It also needs
  `embedded-hal` 0.2.7 and `embedded-hal-async`, which were already in the lock
  file. Its test for a skipped temperature or pressure compares with a wrong
  constant. The test for the humidity finds a chip that restarted.
- `lsm6dsv16x-rs` adds `st-mems-bus`, `st-mem-bank-macro`, `bisync2`,
  `bitfield-struct`, `derive_more` and `half` to the lock file.
- No driver was run on a board.
