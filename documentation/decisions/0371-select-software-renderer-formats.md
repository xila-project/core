# 0371. Link only the software renderer formats that Xila draws

- Date: 2026-12-13
- Status: Proposed
- Source: [Core #1006](https://github.com/xila-project/core/issues/1006)
- Crates: `xila-graphics`, `xila`
- Review trigger: Xila code, a theme or a guest call starts to draw images, canvas buffers, transforms or blend modes.

## Context

`include/lv_conf.h` enabled every `LV_DRAW_SW_SUPPORT_<FORMAT>` option. The
software renderer links blend code for each enabled format, because it
selects the code at run time from the format of the source and destination.
The linker cannot remove it.

Xila draws rectangles, text and layers. No guest call creates an image, an
image source, a canvas buffer, a transform or a blend mode. The indexed canvas
draws filled rectangles, not an image buffer. The classic WT32-SC01 draws to
`RGB565_SWAPPED`.

## Decision

`lv_conf.h` enables only the formats that Xila draws: `RGB565`,
`RGB565_SWAPPED`, `ARGB8888` and `A8`. Each other format has an additive Cargo
feature, `software_draw_<format>`, in `xila-graphics`, and
`graphics_software_draw_<format>` in `xila`. `rendering_xrgb8888` enables
`software_draw_xrgb8888`, because a display of that format needs it.

The features use the `software-draw-<format>` features of `lvgl-rust-sys`
0.4.0, which define the C option. Each option in `lv_conf.h` has an `#ifndef`
guard for that reason.

LVGL draws some styles through a format that the style does not name. A
horizontal gradient blends a line of `RGB888` pixels, so it needs
`software_draw_rgb888`. A vertical gradient fills each line with one color and
needs no other format. A rotated or scaled object without transparency needs
`software_draw_rgb565a8` on an `RGB565` display. Xila code, the theme and the
guest calls use neither.

`A8` stays enabled although nothing in Xila draws it today. LVGL uses it for
drop shadows and rotated glyphs, which a style can request.

## Impact on the design priorities

The measurements of the classic WT32-SC01 firmware are in
[Core #1006](https://github.com/xila-project/core/issues/1006).

- RAM: no change in `.data` and `.bss`.
- Flash memory: the blend code for seven source and destination formats is
  not linked.
- CPU time: no change for the formats that stay enabled. A host test on 13
  December 2026 rendered widgets, opacity layers, clipped corners, shadows, a
  vertical gradient, the logo and screenshots with every format and with this
  set. The pixels are identical.
- Security and stability: a draw in a format that is off draws nothing. It
  does not read or write outside the buffer.

## Alternatives that were rejected

- `software-draw-only-selected-formats` of `lvgl-rust-sys`: it turns off every
  format without a feature. A Cargo feature that removes code is not additive,
  and it overrides the header of each consumer.
- One feature for each of the four formats that Xila needs: a board with an
  `RGB565` display without swapped bytes does not need `RGB565_SWAPPED`. A
  missing feature gives a blank screen with no build error, for a small gain.
- Keep every format: each firmware pays for formats that nothing draws.

## Consequences

A consumer that draws images or canvas buffers in another format must enable
the feature of that format. A consumer with its own `lv_conf.h` must copy the
options and their guards, or it keeps every format.
