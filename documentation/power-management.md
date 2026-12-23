# Power management

This document specifies power management for Xila: the system power states,
the policy that selects them, the executor integration, the wake sources, the
device power states and the battery gauge. Decision
[0350](decisions/0350-power-management.md) records the choices and the
alternatives. [Issue 1096](https://github.com/xila-project/core/issues/1096)
tracks the steps.

Step 1 ([pull request 1111](https://github.com/xila-project/core/pull/1111))
implements the policy, locks and statistics in `task::power`. Core defines
the power device commands, the platform sleep controller contract and the
graphics sleep lock. The shared power device adapter handles the sleep
policy, statistics and wake commands. Platforms integrates light sleep into
its Espressif executor for the ESP32-S3. Board current measurements remain
planned.

## Terms

- **Halt**: the CPU stops until the next interrupt (`waiti`, `wfi`, `wfe`).
  All clocks and peripherals stay on.
- **Light sleep**: the chip gates its high-frequency clocks. RAM and CPU state
  are kept, and execution continues at the same place after the wake.
- **Deep sleep**: the chip powers most of itself down. The wake is a reset,
  and the system boots.
- **Wake source**: a hardware event that ends a light sleep or a deep sleep.
- **Sleep lock**: a count that a driver holds while light sleep would break
  its work.
- **Residency**: the time that the system stays in a state.

## System power states

| State | Entry | Exit | Kept | Lost |
|---|---|---|---|---|
| Active | A task is ready | No task is ready | All | Nothing |
| Idle | Executor idle path, halt instruction | Any interrupt | All | Nothing |
| Light sleep | Executor idle path, when the policy allows it | The sleep timer or an armed wake source | RAM, CPU state, device configuration, monotonic clock | Events on peripherals that cannot wake the chip |
| Deep sleep | Lifecycle `Action::Sleep`, last step of the shutdown pipeline | An armed wake source, then a boot | Storage, UTC where a clock runs in deep sleep, the wake reason | RAM, tasks, connections, monotonic clock |
| Off | Lifecycle `Action::PowerOff` | Power or reset button | Storage | Everything else |

Active and idle exist today. The lifecycle supports `Action::PowerOff`.
A platform advertises only the actions its power controller can perform.

The same states in other systems:

| Xila | Zephyr `pm_state` | ESP-IDF | nRF52840 |
|---|---|---|---|
| Active | `PM_STATE_ACTIVE` | Active | System ON, CPU running |
| Idle | `PM_STATE_RUNTIME_IDLE` | Idle task, `waiti` | System ON idle, clocks requested |
| Light sleep | `PM_STATE_SUSPEND_TO_IDLE`, `PM_STATE_STANDBY` | Light sleep | System ON idle, no high-frequency clock requested |
| Deep sleep | `PM_STATE_SOFT_OFF` | Deep sleep | System OFF |

On the nRF52840 the chip enters System ON idle by itself at each `wfe`. It
keeps the high-frequency clock only while a peripheral requests it. Light
sleep on this chip is therefore not a call. It is the result of every driver
releasing the peripherals that request the clock.

### Light sleep entry

The executor idle path enters light sleep when all these conditions are true:

1. The firmware has the Cargo feature `power_management`.
2. The user enabled the policy (see [Run-time control](#run-time-control)).
3. No sleep lock is held.
4. The time to the next timer of the timer queue is at least the minimum
   residency of the board.
5. The executor has no pending work. The light sleep path checks this with
   interrupts masked. Espressif already does this before halting.
6. No other core can start work or acquire a sleep lock between the check
   and sleep entry.

Otherwise the idle path executes the halt instruction, as today.

The sleep ends at the next timer deadline or when an armed wake source fires.
An interrupt of a peripheral that is not a wake source does not end the
sleep. The handler runs after the wake. A driver that waits for such an
interrupt must hold a sleep lock.

### Deep sleep entry

The caller requests deep sleep with
`lifecycle::request(virtual_file_system, task, Action::Sleep, 0)`. The call
checks write access to `/devices/power` and the `SLEEP` capability before
it accepts the request. The supervisor opens the device before it starts
the shutdown pipeline. It stops tasks, unmounts storage, calls
`Drivers::stop`, then sends `device::power::SLEEP` through the open device.
The pipeline stops the system services that an in-place resume would need.
See [decision 0036](decisions/0036-system-lifecycle.md).

Before the request, the caller selects the wake sources with `SET_WAKE`.
`SET_WAKE` fails with `Unsupported` when the board cannot arm a selected
source. A deep sleep with no wake source is refused, because only a
power cycle could end it.

After the wake, the system boots as after a reset. The platform reads the
reset reason and the wake reason and reports them through `/devices/power`.
A wake from deep sleep is not a crash: the crash subsystem
([issue 900](https://github.com/xila-project/core/issues/900)) must not write
a record for it.

## Policy

### Who decides

The executor idle path decides, because it is the only place that knows that
no task is ready. It asks one function in `task::power`:

```rust
pub fn select_idle_state(
    microseconds_until_next_timer: u64,
    minimum_residency_microseconds: u64,
) -> IdleState; // Halt or LightSleep
```

The function reads the policy and the sleep locks from atomics. It does not
allocate, lock or wake a task, so the idle path can call it with interrupts
masked. `u64::MAX` means that no timer is armed.

The decision uses no heuristic and no history. A sleep lock is a fact, not a
prediction: the driver knows that it needs the clocks.

### Sleep locks

A driver acquires a sleep lock while light sleep would break its work, and
releases it when the work ends:

```rust
use task::power::{LockClass, SleepLock};

let lock = SleepLock::acquire(LockClass::Network);
// The radio is on.
drop(lock);
```

- A lock is a guard value of one byte. It releases its count when it is
  dropped. A leaked guard keeps the system out of light sleep, which is the
  safe failure.
- The state is one count per lock class: eight bytes of static RAM. The
  classes are `Display`, `Network`, `Console`, `Storage`, `Audio`,
  `Bluetooth`, `Peripheral` and `Other`. The class serves diagnostics only:
  `GET_STATISTICS` reports which classes hold a lock. A class supports up
  to 255 held guards. Acquiring one more guard panics to prevent the count
  from wrapping to zero.
- Acquisition and release update the count in a short critical section.
  A driver can do either in an interrupt handler that can enter the
  platform critical section.
- Without the `power_management` feature the guard is a zero-sized type and
  `acquire` does nothing, so a driver needs no conditional compilation.
- Sleep locks do not block deep sleep. Deep sleep is an explicit, privileged
  request, and the driver stop phase runs first.

Applications get no sleep lock. An application keeps the system out of light
sleep only through what it uses: a ready task, a timer, a socket on a radio
that is on, audio output or a lit screen. A lock that any program can hold
is a way to drain a battery without a trace.

### Who holds a lock

| Holder | Lock class | Held while |
|---|---|---|
| Graphics | `Display` | The screen state is not off. Without screen idle dimming, always |
| Wi-Fi driver | `Network` | The radio is on (see [Wi-Fi](#wi-fi)) |
| Bluetooth driver | `Bluetooth` | The controller is enabled |
| USB console | `Console` | A host is connected |
| UART console | `Console` | From a received byte until the console idle period ends |
| Audio output | `Audio` | A stream is open |
| SD card and other bus drivers | `Storage`, `Peripheral` | A transfer waits for an interrupt that cannot wake the chip |
| Firmware update | `Storage` | A transaction is open |

Each synchronous flash or LittleFS operation runs within one poll. The
executor stays active during that operation, so the operation needs no lock.
The virtual file system can yield between operations
([decision 0360](decisions/0360-yield-during-file-system-operations.md)).

### Minimum residency

Entering and leaving light sleep costs time and energy. Each board gives one
constant, the minimum residency, to `select_idle_state`. The initial value is
20 ms on the Espressif boards. It is an estimate. The measurement plan in
[Platforms issue 347](https://github.com/xila-project/platforms/issues/347)
replaces it with a measured break-even time.

### More than one executor

Light sleep stops every core. A board with a second executor
([issue 856](https://github.com/xila-project/core/issues/856),
[Platforms issue 201](https://github.com/xila-project/platforms/issues/201))
may enter light sleep only when every executor is idle. Step 1 does not count
idle executors. Such a board must leave the policy disabled until that count
exists.

### Run-time control

The feature follows the rule for non-essential features: the board crate
compiles it in with a Cargo feature, and the user starts it at run time.

- The policy starts as `Disabled` at each boot. A firmware with the feature
  behaves as a firmware without it until the policy is enabled.
- A user with write access to `/devices/power`
  enables it with `SET_SLEEP_POLICY`. The shell command and the Settings page
  that send the command belong to Applications.
- The platform start-up reads the stored setting
  `/configuration/system/power.json` and sends the command. A missing or
  invalid file leaves the policy disabled.

The existing system power device uses kind `b'P'`. Its adapter,
`drivers_peripherals::power::PowerHandle`, forwards the hardware actions to
`peripherals::power::PowerController`.

| Number | Existing command | Direction | Input | Output |
|---|---|---|---|---|
| `0x00` | `GET_CAPABILITIES` | Read | `()` | `u8` |
| `0x01` | `POWER_OFF` | Write | `u8` exit status | `()` |
| `0x02` | `RESTART` | Write | `u8` exit status | `()` |
| `0x03` | `SLEEP` | Write | `()` | `()` |

The adapter serves the following commands when the board enables
`xila-drivers-peripherals/power_management`. It reads and changes the
system-wide policy in `task::power`. `SET_SLEEP_POLICY` returns
`InvalidArgument` for values other than `0` and `1` and leaves the policy
unchanged. The adapter forwards the wake commands to the board controller.
A controller that uses the default wake methods returns `Unsupported`.

| Number | Command | Direction | Input | Output | Effect |
|---|---|---|---|---|---|
| `0x04` | `GET_SLEEP_POLICY` | Read | `()` | `u8` | `0` disabled, `1` light sleep |
| `0x05` | `SET_SLEEP_POLICY` | Write | `u8` | `()` | Select the policy |
| `0x06` | `GET_STATISTICS` | Read | `()` | `Statistics` | Sleeps, time asleep, held lock classes, last wake reason |
| `0x07` | `GET_WAKE` | Read | `()` | `Wake` | Wake sources armed for deep sleep |
| `0x08` | `SET_WAKE` | Write | `Wake` | `()` | Select the wake sources for deep sleep |

The device payload for statistics is 12 bytes without padding: `u32` light sleeps, `u32`
milliseconds asleep, `u8` bit set of held lock classes, `u8` last wake reason
and two reserved bytes. The device adapter encodes the counters from
`task::power::Statistics`. The Rust type does not define the device payload
layout. `Wake` is 8 bytes: `u32` seconds until the timer wake
(`0` for none), `u8` bit set of sources and three reserved bytes. Source
bit 0 selects the timer and bit 1 selects a pin source. Encoders set the
reserved bytes to zero. Both payloads use plain data (decision 0060).

The existing capability bits are `POWER_OFF` (`1 << 0`), `RESTART`
(`1 << 1`) and `SLEEP` (`1 << 2`). `Capabilities` gains three bits: `LIGHT_SLEEP` (`1 << 3`), `WAKE_TIMER`
(`1 << 4`) and `WAKE_PIN` (`1 << 5`).

## Executor integration

The executors already wait without polling. The Espressif loop masks
interrupts, checks its work flag and executes `waiti 0` on Xtensa or `wfi`
on RISC-V. The Nordic driver re-exports the shared Cortex-M executor
(`drivers/shared/src/executor/cortex_m.rs` in Platforms). That executor
uses `wfe` after a poll. A task wake or stop request signals it with `sev`.
The Embassy timer queue arms one hardware alarm for the next deadline.

The Espressif idle path in Platforms uses this trait from `peripherals::power`.
The same module defines `WakeReason`. The `task::power` module re-exports it.

```rust
pub trait SleepController {
    /// Microseconds until the next timer of the timer queue.
    fn microseconds_until_next_timer(&self) -> u64;
    /// Shortest sleep that saves energy on this board.
    fn minimum_residency_microseconds(&self) -> u64;
    /// Enter light sleep until the next timer or a wake source.
    /// Called on the executor thread with interrupts masked.
    fn light_sleep(&mut self) -> WakeReason;
}
```

The idle path of a platform executor becomes:

```rust
// Interrupts are masked and the work flag is clear.
match task::power::select_idle_state(
    controller.microseconds_until_next_timer(),
    controller.minimum_residency_microseconds(),
) {
    IdleState::Halt => halt(),
    IdleState::LightSleep => {
        if let Some((microseconds_asleep, reason)) = enter_light_sleep(&mut controller) {
            task::power::record_light_sleep(microseconds_asleep, reason);
        }
    }
}
```

The decision and the sleep entry run with interrupts masked, after the check
of the work flag. A wake-up that arrives after the check stays pending. On
the halt path it ends the halt at once, as today. On the light sleep path, an
asserted wake source makes the hardware reject the sleep, and the call
returns at once. The platform records only a completed light sleep. The
wrapper in the example calls the controller and measures the time asleep.

The hook sits beside the two other executor hooks: `ExecutorActivity`
(`task_metrics`, decision 0050) measures the wait, and `ExecutorHeartbeat`
(`watchdog`, [decision 0351](decisions/0351-supervise-executors-with-a-hardware-watchdog.md))
wraps the poll. Time in light sleep counts as idle time in the task metrics.

### Periodic wake-ups to remove

Light sleep saves nothing while a task wakes the executor many times per
second. Two loops do that today:

- The network runner polls an enabled interface with its link up at least
  every 20 ms (`MAX_POLL_INTERVAL` in
  `subsystems/network/src/manager/runner.rs`), because the device contract
  has no receive wake-up. The runner must wait for the stack's next poll time
  or for a wake-up from the driver's receive interrupt. A disabled interface,
  or an interface with its link down, is polled once each second.
- The graphics loop runs the LVGL timer handler about every 33 ms, because
  LVGL polls the input devices. While the screen is off, the loop must wait
  for the input interrupt instead of the LVGL period.

`GET_STATISTICS` reports the number of sleeps, which shows the wake-up rate
before and after these changes.

## Wake sources

| Source | WT32-SC01 Plus (ESP32-S3) | WT32-SC01 (ESP32) | Arduino Nano 33 BLE (nRF52840) |
|---|---|---|---|
| Timer, light sleep | Low-power timer, armed for the next timer deadline | Same | RTC1, always running |
| Timer, deep sleep | Low-power timer | Low-power timer | None: System OFF stops every clock |
| Touch panel interrupt | GPIO 7, light and deep sleep | GPIO 39, light and deep sleep | No touch panel |
| Button | BOOT on GPIO 0, deep sleep only (the pin is also the display command line) | None on a free pin | Reset button only |
| Console | USB Serial/JTAG cannot wake the chip: the console holds a lock while a host is connected | UART0 receive edge, light sleep only. The byte that wakes the chip is lost | USB power detection, light sleep and System OFF |
| Header pin | An exposed pin in light sleep. An exposed low-power pin (0-21) in deep sleep | An exposed pin in light sleep. An exposed low-power pin in deep sleep | Any pin with sense, light sleep and System OFF |
| Wi-Fi beacon | No wake source in the current board driver | Same | No radio driver |

The touch interrupt pins are from the board files in Platforms. The firmware
does not read them today: the touch panels are polled. Their level and
pull-up are to be checked on the boards.

The driver that owns a source configures it. The sleep controller uses the
armed sources when it enters sleep.

- The timer source belongs to the `SleepController`.
- A pin source belongs to the driver that owns the pin: the touch driver, or
  the GPIO device node for a header pin (a wake command of the GPIO class,
  to add with step 4).
- The console source belongs to the console driver.

## Timekeeping across sleep

Decision 0029 separates the monotonic clock from UTC. Decision 0063 keeps the
real-time clock device separate from the timer source.

| Clock | Halt | Light sleep | Deep sleep |
|---|---|---|---|
| Monotonic (Embassy time driver) | Runs | Continues. Espressif: esp-hal advances its counter by the time that the low-power timer measured. Nordic: RTC1 keeps counting | Restarts at zero at boot |
| Timer queue | Alarm fires | The sleep timer replaces the alarm. The time driver arms the alarm again after the wake | Empty at boot |
| UTC | Runs | Follows the monotonic clock | Espressif: restored from the internal real-time clock when the `real-time-clock` feature is on. Nordic: restarts from the build date (Platforms decision 0032) |

Requirements for a time driver:

- After a light sleep, the monotonic clock never goes backwards and never
  misses the time asleep.
- After the wake, the driver processes the timer queue before the executor
  polls, so that due timers wake their tasks.
- A sleep deadline in the past must end the sleep at once.

The accuracy during a light sleep is the accuracy of the low-frequency clock.
No Espressif board file selects a slow clock, so esp-hal uses the internal
RC oscillator. The Nano 33 BLE selects the internal RC oscillator of the
nRF52840. Their drift is larger than that
of the main crystal. The error is to be measured (row L3 of the plan). The
network time service corrects UTC at its next synchronization.

## Device power states

A device is in one of three states:

| State | Meaning |
|---|---|
| Active | The device works and can hold a sleep lock |
| Suspended | The device keeps its configuration and uses the least current that allows a fast resume. It holds no sleep lock |
| Off | The device is stopped. A resume configures it again |

A driver implements one trait from `peripherals::power`:

```rust
pub trait DevicePower {
    fn set_power_state(&mut self, state: DevicePowerState) -> Result<(), Error>;
}
```

The default implementation does nothing, so a driver without power control
stays valid.

The usage count is the open count of the device node. The adapter in
`drivers_peripherals` already sees every open and close. It resumes the
device at the first open and suspends it at the last close. This gives device
runtime power to every device class without a second count and without new
calls in applications. Zephyr recommends the same model, with usage counts,
over a suspend of every device at each system sleep.

Devices that are not used through a node follow their subsystem:

| Device | Active | Suspended | Off |
|---|---|---|---|
| Screen | Panel on, backlight at the chosen level | Backlight off, panel in sleep-in, touch interrupt armed | Before deep sleep |
| Touch panel | Polled or interrupt driven | Monitor mode, interrupt armed | Before deep sleep |
| Wi-Fi | Radio on, modem sleep while associated | Not used in step 2 | Radio off |
| Console (USB) | Host connected | No host: controller disabled until power is detected (Nordic) | Before deep sleep |
| Audio amplifier | Stream open | Amplifier disabled | Before deep sleep |
| SD card | Mounted | Clock stopped between transfers | Unmounted |

Before a deep sleep, the lifecycle driver stop phase (`Drivers::stop`) sets
every device to off. No device is suspended before a light sleep: a device
that cannot work across a light sleep holds a sleep lock instead.

### Display

- Graphics holds the `Display` lock while the screen state is not off. The
  backlight is a PWM output on the peripheral clock, which light sleep gates.
- Screen idle dimming (Cargo feature `screen_idle`) tracks
  `graphics::ScreenState::{Awake, Dimmed, Off}` and controls the
  backlight ([decision 0353](decisions/0353-dim-and-turn-off-the-idle-screen.md)).
  Graphics releases the lock after it turns off the backlight. When input
  wakes the screen, graphics acquires the lock before it restores the
  backlight. A failed restore leaves the screen off and releases the lock.
- Without `screen_idle`, graphics holds the `Display` lock for its lifetime.
  Light sleep on a board with a screen needs both features.
- Panel suspend is planned in [issue 1279](https://github.com/xila-project/core/issues/1279).
  The screen driver will suspend the panel when the backlight goes off and
  resume it before graphics restores the backlight.
- The panel needs time after sleep-out before it shows a frame. Panel
  controllers that follow the MIPI display command set specify up to 120 ms. Screen idle dimming
  already withholds the input that wakes a dark screen, so the delay does not
  cause a blind touch.
- The planned screen power commands are `GET_POWER_STATE` and
  `SET_POWER_STATE`. Brightness `0` controls the backlight only.

### Wi-Fi

- The Wi-Fi driver holds the `Network` lock while the radio is on. The board
  driver cannot wake from light sleep for a Wi-Fi beacon, so the policy
  keeps the board in the idle state while the radio is on.
- While associated, the driver selects modem sleep (`PowerSaveMode::Minimum`):
  the radio sleeps between the beacons that carry the traffic indication. The
  ESP-IDF 6.1 documentation gives, for the ESP32-S3 at 160 MHz with a traffic
  indication in every beacon, 40.1 mA on average with modem sleep, 20.7 mA with
  modem sleep and frequency scaling, and 2.45 mA with automatic light sleep.
  These figures are for the module, not for a Xila board.
- The user lowers the current further by turning the radio off (decision
  0028, bounded Wi-Fi controls). The lock is then released.
- Light sleep with a kept association needs a beacon wake source in the radio
  library. It is a later step and depends on upstream support.
- Before a deep sleep the driver stops the radio. After the wake, the boot
  joins the stored network as after a reset.

### Watchdog

Light sleep follows the watchdog rules in
[decision 0351](decisions/0351-supervise-executors-with-a-hardware-watchdog.md).

- The supervisor task sleeps on a timer of a quarter of the timeout. This
  timer is in the timer queue, so a light sleep always ends in time for the
  next check.
- An executor in its idle wait is healthy for the supervisor. A light sleep
  happens inside the idle wait.
- A hardware watchdog that counts during a light sleep is fed at each check.
  One that stops during a light sleep loses nothing.
- Before a deep sleep, the driver stop phase stops the watchdog where the
  hardware allows it. The nRF52840 watchdog cannot be stopped: its behaviour
  in System OFF is to be checked on the board.
- A wake from deep sleep must be reported as its own reset reason, not as a
  watchdog reset.

## Battery gauge

The power supply class of [issue 147](https://github.com/xila-project/core/issues/147)
stays a separate device class: the system power device performs actions, and
a power supply reports a state.

- Contract: `device::power_supply`, kind byte `b'b'`, one command `GET_STATUS`
  that returns the state (charging, discharging, full, not present, unknown),
  the voltage in millivolts and the charge in percent when known.
- Node: `/devices/power_supply/<name>`.
- Voltage driver: a generic Core driver that reads millivolts from an ADC
  device node ([issue 1078](https://github.com/xila-project/core/issues/1078))
  and converts them with `battery-percent`. Because it uses a device node, a
  user can mount it at run time on a header pin with a voltage divider.
- Fuel gauge chips implement the same contract in Platforms.
- The graphical shell reads the node when it exists and hides the battery
  icon otherwise.
- The gauge reads the voltage on a timer. The period is 30 s or more, so that
  the gauge does not prevent light sleep.

None of the three supported boards has a battery circuit. The first user is a
board with a divider on a header pin.

## Cargo features and run-time control

Each part follows the rule for non-essential features: a Cargo feature that
the board crate selects, a driver or service that the user mounts or enables
at run time, or both.

| Part | Cargo feature | Run time |
|---|---|---|
| Sleep policy, sleep locks, statistics, light sleep | `power_management` (Core façade `xila/power_management`, crate feature `task/power_management`). Board drivers: `power-management` in Platforms | Compiled in, disabled at boot. The user enables it with `SET_SLEEP_POLICY` or the stored setting |
| Sleep policy, statistics and wake commands | `xila-drivers-peripherals/power_management` | The adapter reads the task state and forwards wake commands to the board controller |
| Deep sleep | The existing `power` driver feature of the board | Runs only on a lifecycle request from a user with write access to `/devices/power` |
| Timer wake source | Part of `power_management` | Light sleep: armed by the policy. Deep sleep: selected with `SET_WAKE` |
| Touch and button wake sources | Part of the board driver under `power-management` | Selected with `SET_WAKE`. Light sleep arms the touch source while the screen is off |
| Header pin wake source | The `gpio` feature and `power_management` | The user arms it on the GPIO device node |
| Console wake source | The console feature of the board and `power_management` | Armed by the console driver |
| Device runtime power | `power_management` | Follows the open count of each device node |
| Screen power state | `screen_idle` (graphics) | The user sets the timeouts in the appearance settings. Zero disables them |
| Wi-Fi modem sleep | None: one call in the existing Wi-Fi driver | Active while the radio is on |
| Battery gauge class | `power_supply` | The board mounts the node of a fuel gauge at boot. The user mounts or unmounts the voltage driver on an ADC node |

With `power_management` off, the sleep lock is a zero-sized type and
`select_idle_state` always returns `IdleState::Halt`. The command identifiers
and payload layouts are available in both builds. With the adapter's
`power_management` feature off, it returns `Unsupported` for commands
`0x04` to `0x08`. `GET_CAPABILITIES` returns the board controller's bits
in both builds.

## RAM and flash memory

The first row records the change in the `xila-task` release archive on
`thumbv7em-none-eabihf` with Rust 1.100.0 before linking
([pull request 1111](https://github.com/xila-project/core/pull/1111)).
The other rows contain estimates. Measure each board integration with the Core size probe (decision 0344) and the board image
budgets ([Platforms issue 321](https://github.com/xila-project/platforms/issues/321))
in the pull request of each step.

| Part | Static RAM | Flash |
|---|---|---|
| Policy, sleep locks, statistics (`task::power`) | 24 bytes of `.bss` | 702 bytes of `.text`, 94 bytes of `.rodata` |
| One sleep lock guard in a driver | 1 byte | About 30 bytes for each acquire and release |
| Power device commands | The board controller stores the wake selection | Depends on the board controller and how the adapter is compiled |
| Device power trait and open-count calls | 1 byte for each device node | 100-200 bytes, plus the code of each driver |
| Espressif light and deep sleep (esp-hal `LowPower`) | The sleep entry code runs from RAM, because the flash is not available during the transition. Estimate: 2-4 KiB of internal RAM | 4-8 KiB |
| Nordic System OFF and pin sense | None | Under 300 bytes |
| Power supply class and voltage driver | About 16 bytes for each gauge | 1-2 KiB with one curve of `battery-percent` |

The RAM used by the Espressif sleep code is the main cost. If the measurement
exceeds the estimate, the internal RAM budget of the board and the 256 KB
target (workspace decision 0005) decide whether a board enables the feature.
The Nano 33 BLE needs no sleep entry code for light sleep.

## What each driver must implement

| Driver | Requirement |
|---|---|
| Platform executor | Call `select_idle_state` in the idle path with interrupts masked. Record each light sleep |
| Platform time driver | Report the time to the next timer. Arm the alarm again after a light sleep. Keep the monotonic clock continuous |
| `SleepController` | Arm the sleep timer, enter light sleep, return the wake reason. Give the minimum residency |
| `PowerController` | `sleep` enters deep sleep with the selected wake sources and does not return. Report the new capability bits. Report the reset and wake reasons at boot |
| Driver with an interrupt that cannot wake the chip | Hold a sleep lock from the start of the work to its end |
| Driver with a wake source | Arm the source when it is selected. Clear it after the wake |
| Device node driver | Implement `DevicePower` when the hardware has a lower state |
| Lifecycle `Drivers::stop` | Set every device to off before a deep sleep |

## Steps

1. `task::power`: policy, sleep locks, `select_idle_state`, statistics, host
   tests. No board change.
2. Core defines and serves the device commands, defines `SleepController`
   and holds the graphics lock. Platforms adds light sleep entry on the
   WT32-SC01 Plus, with locks in the Wi-Fi, console and speaker drivers.
3. Remove the periodic wake-ups: network receive wake-up, touch interrupt
   while the screen is off, panel sleep-in.
4. Deep sleep on the three boards: wake selection, wake reason at boot.
5. Device runtime power from the open count of device nodes. Nordic
   high-frequency clock release.
6. Battery gauge ([issue 147](https://github.com/xila-project/core/issues/147)).

Each step measures RAM and flash on a 32-bit target. Steps 2 to 5 need the
current measurements of [Platforms issue 347](https://github.com/xila-project/platforms/issues/347).
