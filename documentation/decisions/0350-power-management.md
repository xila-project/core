# 0350. Select sleep states in the executor idle path with sleep locks

- Status: Proposed
- Date: 2026-12-06
- Source: [Core #1096](https://github.com/xila-project/core/issues/1096)
- Crates: `task`, `lifecycle`, `device`, `peripherals`, `drivers_peripherals`, `graphics`, `network`
- Review trigger: A measured board shows that light sleep saves less than its RAM and flash cost, or a radio library can keep an association during light sleep.

## Context

The platform executors halt the CPU between polls. The graphics subsystem
can dim or switch off the backlight ([decision 0353](0353-dim-and-turn-off-the-idle-screen.md)).
The lifecycle has a `Sleep` action and the existing power device has a
`SLEEP` command ([decision 0036](0036-system-lifecycle.md)). Board power
controllers do not implement sleep.
[Issue 503](https://github.com/xila-project/core/issues/503) asks for the
sleep and wake configuration and for the behaviour of clocks and peripherals
across a suspend.

The `Sleep` action runs the whole shutdown pipeline before the hardware
action. Tasks are stopped and storage is unmounted, so the action cannot
resume the system in place.

Three other designs were read on 2026-12-06. Zephyr selects a state from the
time to the next event, the residency of each state and state locks, and it
prefers device runtime power management with usage counts. ESP-IDF enters
light sleep from the idle task when no driver holds a lock. The embassy-stm32
low-power executor enters a stop mode when no peripheral blocks it and the
next timer is far enough.

## Decision

The specification is [`documentation/power-management.md`](../power-management.md).

1. **States.** Xila has four power states below active: idle (CPU halted),
   light sleep (clocks gated, RAM kept, execution resumes in place), deep
   sleep (the wake is a reset) and off.
2. **Light sleep is a policy of the executor idle path.** The idle path
   enters light sleep when the user enabled the policy, no sleep lock is
   held, and the next timer is at least the minimum residency of the board
   away. Otherwise it halts the CPU as today.
3. **Sleep locks.** A driver holds a sleep lock while light sleep would break
   its work. Wi-Fi holds one while the radio is on. Graphics holds one while
   the screen is not off. Applications get no lock.
4. **Deep sleep is the lifecycle `Sleep` action.** It keeps the existing
   shutdown pipeline. The caller selects the wake sources on `/devices/power`
   before the request.
5. **The policy lives in `task::power`.** The executor loops in Platforms
   already use `task` for the activity metrics and the watchdog heartbeat.
   The hardware mechanism is a trait in `peripherals::power`.
6. **Wake sources belong to drivers.** The driver that owns a pin, a console
   or a timer arms its wake source.
7. **Device runtime power follows the open count of the device node.** No
   device is suspended before a light sleep.
8. **Feature gating.** The Cargo feature `power_management` compiles the
   policy in. The policy starts disabled at each boot, and the user enables
   it at run time. The battery gauge is a separate device class behind
   `power_supply`, mounted by the board or by the user.

## Impact on the design priorities

- RAM: the policy adds 24 bytes of `.bss` to the `xila-task` release archive
  for `thumbv7em-none-eabihf` with Rust 1.100.0. Each lock guard is one byte.
  [Pull request 1111](https://github.com/xila-project/core/pull/1111) records
  the measurements. The Espressif sleep entry code runs from
  RAM. Estimate: 2-4 KiB of internal RAM, to be measured before a board
  enables the feature.
- Flash memory: the same archive gains 702 bytes of `.text` and 94 bytes of
  `.rodata` before linking. Estimate: 4-8 KiB for the Espressif sleep code.
  With the feature off, the lock is a zero-sized type and adds no code.
- CPU time: not measured. The idle path gains a few atomic loads before each
  halt. Light sleep adds entry and exit time, bounded by the minimum
  residency.
- Security and stability: not measured. Only users with write access to
  `/devices/power` change the policy or request deep sleep. A leaked lock
  keeps the system out of light sleep.
- Maintainability: not measured. One guard type is the whole driver
  interface for light sleep.

## Alternatives that were rejected

- A power manager task that requests sleep. A task cannot know that the
  executor is idle, and it adds a future and its own wake-ups.
- Latency requests beside the locks, as in Zephyr. Each request costs RAM and
  flash, and no Xila driver needs one today.
- A suspend of every device before each light sleep, as in Zephyr's
  system-managed mode. It is too slow for idle periods of tens of
  milliseconds, and every driver would need suspend code.
- Light sleep as the meaning of the lifecycle `Sleep` action. The pipeline is
  terminal and unmounts storage.
- A new `power` subsystem crate. The state is a few atomics, and the executor
  loops would still need `task`. Revisit if the device power code grows.
- A sleep lock for applications. A program could keep the board awake without
  a trace.
- A policy that is active whenever the feature is compiled. The rule for
  non-essential features asks that the user starts it, and a first firmware
  with an unmeasured sleep path must stay usable.

## Consequences

- A board with the radio on, a lit screen or a connected USB host stays in
  the idle state. Light sleep serves a board with the screen off and the
  radio off, until the radio library gains a beacon wake source.
- Light sleep on a board with a screen needs the `screen_idle` feature.
- The network runner and the graphics loop must stop their periodic polls, or
  the minimum residency is never reached.
- A driver that waits for an interrupt that cannot wake the chip and holds no
  lock receives the interrupt late. Each such driver must be reviewed when
  its board enables the feature.
- Timed deep sleep is not possible on the nRF52840: System OFF has no timer.
- The current draw of each state is unknown until the measurements of
  [Platforms issue 347](https://github.com/xila-project/platforms/issues/347).

## References

- [Issue 1096](https://github.com/xila-project/core/issues/1096)
- [Issue 503](https://github.com/xila-project/core/issues/503)
- [Issue 147](https://github.com/xila-project/core/issues/147)
- [Issue 1088](https://github.com/xila-project/core/issues/1088)
- [Platforms issue 347](https://github.com/xila-project/platforms/issues/347)
- [`documentation/power-management.md`](../power-management.md)
- [0036. Separate shutdown from hardware power control](0036-system-lifecycle.md)
- [0029. Separate monotonic time from adjustable UTC](0029-clock-domains.md)
- [0050. Make task activity metrics optional and portable](0050-task-metrics.md)
- [Zephyr power management](https://docs.zephyrproject.org/latest/services/pm/index.html)
- [ESP-IDF power management](https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/api-reference/system/power_management.html)
- [ESP-IDF sleep modes](https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/api-reference/system/sleep_modes.html)
- [embassy-stm32 low-power module](https://github.com/embassy-rs/embassy/blob/main/embassy-stm32/src/low_power.rs)
