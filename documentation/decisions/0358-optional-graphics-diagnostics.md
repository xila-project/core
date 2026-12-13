# 0358. Make graphics diagnostics optional

- Date: 2026-12-07
- Status: Proposed
- Issues: [Core #1102](https://github.com/xila-project/core/issues/1102), [Core #1103](https://github.com/xila-project/core/issues/1103)

## Context

The graphics manager reserved a queue for 512 injected events and created
two virtual input devices at startup. The Debug application and host tests
use these devices. No board needs them to read physical input.

The LVGL theme retains the constructors of some widgets with no caller.
Core, Platforms and Applications each select an LVGL header in the
invoking workspace.

## Decision

Use the `input_injection` and `user_interface_inspection` Cargo features for remote input
and read-only diagnostics. Both are off by default. With injection enabled,
create the empty queue and register the virtual pointer and keypad at startup.
Modal dialogs assign input focus when they open, so the keypad must already exist.
Reserve storage for 512 events when the first event is queued. If the
reservation fails, return an out-of-memory error and retry on the next injection.
See [Core #1240](https://github.com/xila-project/core/issues/1240).
Require both features for a semantic click. A screenshot or tree request
uses only `user_interface_inspection`.

In Core's LVGL header, disable animated images, arc labels, image buttons,
menus and tables. Keep the existing guest calls and all widget types that
those calls can create. This preserves the graphics call identifiers and
the feature mask.

## Consequences

With `input_injection` off, Core reserves no queue, creates no virtual
devices and runs none of their read timers. On a 32-bit target, deferring
event storage saves 3,072 bytes of heap at startup with injection enabled.

Consumers that send input or inspect the UI must enable the features
they use when they update their Core revision. Consumers with their own
LVGL header must update it to get the widget savings. Per-widget Cargo
features also need cooperation from the LVGL dependency, which processes
the C header before Core builds.
