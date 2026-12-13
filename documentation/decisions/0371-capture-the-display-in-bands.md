# 0371. Capture the display in bands

- Date: 2026-12-13
- Status: Proposed
- Issue: [Core #1231](https://github.com/xila-project/core/issues/1231)
- Related: [0370. Share the console protocol](0370-share-the-console-protocol.md)

## Context

The WT32-SC01 cannot hold an extra 320 by 480 pixel image. The former
capture path also allocated an LVGL draw buffer and a copy for each overlay
while it held the base image.

## Decision

Render 1 to 16 rows at a time in display coordinates. Draw the active
screen, top layer and system layer in that order. RGB565 draws all three
into one buffer. RGBA8888 uses a second band when it needs to blend overlays
with the existing straight-alpha rounding. Reuse the pixel storage until
the capture ends. The `user_interface_inspection` feature gates this code.

Release the graphics lock before the consumer waits for output. Widget
content can change between bands. Stop when the active screen or display
resolution changes. On desktop, callers can collect an owned RGBA8888 image
under one lock. Both paths use the same renderer.

## Tradeoffs

With eight rows at 320 pixels, capture reserves 5,120 bytes for RGB565
pixels. LVGL can also allocate draw tasks and temporary layers for the
widgets it draws. The renderer visits the scene once per band. The issue
records the measured heap and flash costs.

Holding the graphics lock while the consumer waits for output can block
synchronous graphics calls on the same executor. Display controller
readback remains an option when the controller and board wiring support it.
