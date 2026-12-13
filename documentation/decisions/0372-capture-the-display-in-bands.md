# 0372. Capture the display in bands

- Date: 2026-12-13
- Status: Accepted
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

LVGL does not draw a layered object that has only one row in the rendered
area ([Core #1238](https://github.com/xila-project/core/issues/1238)). Render
one more row above and below each band. Stream only the rows of the band.

Return an error instead of an incomplete image. LVGL completes a render when
it cannot allocate a layer buffer, so the capture watches the allocator of the
draw buffers. LVGL panics when another of its allocations fails. Check the
memory reserve of [0364](0364-reserve-memory-for-lvgl-and-report-assertions.md)
when the capture starts and before each band.

Release the graphics lock before the consumer waits for output. Widget
content can change between bands. Stop when the active screen or display
resolution changes. On desktop, callers can collect an owned RGBA8888 image
under one lock. Both paths use the same renderer.

## Tradeoffs

With eight rows at 320 pixels, the RGB565 pixel buffer has ten rows and uses
6,400 bytes. This is the pixel buffer only. LVGL also allocates draw tasks, and
layers and shadows allocate more. The peak extra heap was 8,592 bytes for the
host test scene without a layered object, and 15,099 bytes with a layered
object of 200 by 90 pixels. The two extra rows add 1,280 bytes and also cost
CPU time. The renderer visits the scene once per band. The issue records the
heap and flash costs.

Rotated or scaled edges can differ slightly from a full frame, because LVGL
transforms each band separately.

The reserve check does not guarantee that each allocation succeeds. One band
can need more than the reserve.

Holding the graphics lock while the consumer waits for output can block
synchronous graphics calls on the same executor. Display controller
readback remains an option when the controller and board wiring support it.
