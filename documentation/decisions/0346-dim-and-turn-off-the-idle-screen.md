# 0346. Dim and turn off the screen backlight when idle

- Status: Accepted
- Date: 2026-12-06
- Source: [Issue 1095](https://github.com/xila-project/core/issues/1095)
- Crates: `xila-graphics`, `xila`
- Review trigger: A board needs a wake source other than input, or the measured cost of the idle check on a 32-bit target exceeds the measurements in issue 1095.

## Context

A backlight that stays at full level wears out, uses power and shows the interface to anyone who passes. Core can set the brightness ([issue 855](https://github.com/xila-project/core/issues/855)), but nothing changes it when nobody uses the device. LVGL keeps an inactivity time for each display, but it counts only pressed states: pointer moves, wheel steps and injected input do not reset it.

## Decision

Track the time of the last input in the input read callback. Compare it in the graphics loop after each LVGL timer handler. Add no task, no timer and no wake-up.

- Put the behavior behind the `screen_idle` Cargo feature. A board crate enables it. The user can also turn it off at run time: a timeout of zero never dims or never turns the backlight off, and both timeouts are zero by default.
- Store the timeouts in the appearance record, now version 3. The record holds them also in builds without the feature, so that a saved preference survives such a build. Records of versions 1 and 2 load with both timeouts at zero.
- After the first timeout, set a quarter of the chosen level, not below the minimum brightness. After the second timeout, set zero.
- Deliver the first input while the screen is dimmed. Withhold the first input while the backlight is off, and the rest of that touch or key press, so that a tap on a dark screen cannot press a button.
- Keep a level that a caller sets while the screen is blank, and restore it on wake.
- Leave a screen without brightness control alone.

## Impact on the design priorities

- RAM: one shared state record and per-device input tracking. Issue 1095 records the linked Cortex-M size.
- Flash memory: the Cargo feature gates the idle loop and input filter. The appearance record keeps the timeouts in all builds.
- CPU time: the loop checks one state byte when both timeouts are zero. It reads the clock and checks the timeouts only when idle handling is active.
- Security and stability: the interface receives no wake input while the backlight is off. A session lock needs separate work to restrict shell navigation and keyboard focus ([Applications issue 362](https://github.com/xila-project/applications/issues/362)).
- Maintainability: the input filter and graphics loop share one module for the backlight state.

## Alternatives that were rejected

A separate task that polls the idle time adds a stack and a periodic wake-up. LVGL's inactivity time ignores pointer moves and is not declared in the headers that the bindings use. Delivering the waking touch makes a tap on a dark screen press whatever is under the finger.

## Consequences

The graphics loop keeps its LVGL timer cadence while the backlight is off. Lengthening the sleep of the loop in that state would save more power and is tracked in issue 1095. A touch controller that reports spurious presses wakes the screen. A host with a mouse wakes the screen on any pointer move.

The executor light-sleep policy is tracked in [issue 1096](https://github.com/xila-project/core/issues/1096). A display driver can use its sleep locks while the backlight is on. The screen idle feature only controls backlight brightness.

## References

- [Issue 1095](https://github.com/xila-project/core/issues/1095)
- [Issue 855](https://github.com/xila-project/core/issues/855)
- [Issue 503](https://github.com/xila-project/core/issues/503)
- [`subsystems/graphics/src/screen_idle.rs`](../../subsystems/graphics/src/screen_idle.rs)
