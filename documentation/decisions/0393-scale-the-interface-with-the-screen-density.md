# 0393. Scale the interface with the screen density

- Status: Accepted
- Date: 2026-12-23
- Source: Recorded ([Issue 1399](https://github.com/xila-project/core/issues/1399))
- Crates: `device`, `xila-graphics`
- Review trigger: One firmware image supports panels with different densities, or a board needs a font size that no text uses.

## Context

The theme gives the size of a control in density-independent pixels: 160 of
them are one inch. LVGL used its default of 130 dots per inch for each
display, because no code gave the density of the panel. A 40 pixel button was
33 pixels high on each panel: 5 mm at 165 dots per inch and 4 mm at 217.

The sizes of the text fonts were constants: 10, 14, 18 and 28 pixels. The
same font is a third smaller to the eye on a panel of 217 dots per inch
than on a panel of 143.

Each application also selected its own margins, in physical pixels.

## Decision

- The screen class has the command `GET_DENSITY`. A driver returns the dots
  per inch of its panel, or `Unsupported`. The display reads the value once
  when it starts. It ignores a value outside 60 to 600 and logs a warning.
  Without a value, LVGL keeps its default.
- `XILA_FONT_SIZES` sets the sizes of the small, medium, large and extra large
  font at build time. The default stays `10,14,18,28`. The font symbols state
  the role (`xila_font_medium`) and not the size.
- `graphics::page` holds the shared margin, gap and widths of a page in
  density-independent pixels. Native applications are to use it in place of
  their own numbers.

A board selects font sizes that agree with its density. The two settings are
separate, because the density is known by the driver at run time and the fonts
are constant data.

## Impact on the design priorities

Flash memory of the four English text fonts with the 59 symbols, 4 bits for
each pixel, compiled with `-Os` for `thumbv7em-none-eabihf` on 2026-12-23:

| Sizes          |  Bytes | Difference |
| -------------- | -----: | ---------: |
| 10, 14, 18, 28 | 66,204 |          0 |
| 12, 16, 20, 28 | 73,024 |     +6,820 |
| 12, 16, 20, 24 | 64,540 |     -1,664 |

The default sizes do not change the fonts. The density adds one device command
at the start and no RAM.

## Alternatives that were rejected

- Scale the fonts at run time. It needs a font engine or a scaled draw of
  each glyph. The cost is CPU time for each redraw and lower edge quality.
- Build all sizes and select them at run time. Each extra size from 10 to 28
  pixels costs 6 to 34 kilobytes of flash memory.
- Set the density in `lv_conf.h` for each board. The boards share one
  configuration file, and the panel driver already knows its panel.
- Calculate the font sizes from the density at build time. The fonts are built
  before the board selects its driver.

## Consequences

- A custom `lv_conf.h` must name `xila_font_medium` as the default font.
- Controls grow on a panel that reports more than 130 dots per inch and shrink
  below that value. An application with fixed pixel sizes can need changes.
- The build stops when a large size with a Chinese or Japanese locale exceeds
  the font format of LVGL. `LV_FONT_FMT_TXT_LARGE` removes that limit.
