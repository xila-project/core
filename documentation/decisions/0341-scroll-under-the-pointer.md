# 0341. Scroll under the pointer

- Status: Proposed
- Date: 2026-12-01
- Source: [Core issue 1014](https://github.com/xila-project/core/issues/1014)
- Crates: `xila-graphics`

## Context

A mouse wheel must scroll the widget under the pointer. The LVGL 9.6.0
pointer `enc_diff` path uses the last click-focused widget and shares state
with an active press. Its rotary sensitivity does not reliably move a default
list by one notch.

## Decision

Use LVGL hit testing on the input device's display. Scroll the nearest
ancestor that can move in the requested direction. Apply 42 pixels for each
notch, based on the desktop convention of three lines and the Core default
font size of 14 pixels. Multiply in 32 bits and limit the distance to the
remaining scroll range. Apply the scroll without animation or extra storage.

If a wheel step scrolls during a press, tell LVGL to wait for the release.
LVGL sends a press-lost event. The release ends the press without a click.
A virtual list can bind the pressed row to a different entry during a
scroll. If the wheel cannot move the content, keep the press.

When hit testing finds no widget or no ancestor can scroll in the requested
direction, send the original signed step count as `LV_EVENT_ROTARY` on the
display so the shell can use it for navigation.

Gate the behavior with `pointer_wheel`. The two-byte field uses existing
padding. The `InputData` payload stays 10 bytes on Cortex-M in both builds.

## References

- [LVGL pointer input](https://github.com/lvgl/lvgl/blob/v9.6.0/docs/src/main-modules/indev/pointer.mdx)
- [Windows wheel scroll defaults](https://learn.microsoft.com/en-gb/windows/win32/inputdev/about-mouse-input)
- [Platforms issue 306](https://github.com/xila-project/platforms/issues/306)
