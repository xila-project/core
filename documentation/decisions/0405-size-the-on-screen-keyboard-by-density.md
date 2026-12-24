# 0405. Size the on-screen keyboard by the screen density

- Status: Accepted
- Date: 2026-12-24
- Source: [Core #1406](https://github.com/xila-project/core/issues/1406)
- Crates: `xila-graphics`
- Review trigger: A board has a small dense screen and a build with all glyph sets.

## Context

The height of the keyboard was one third of the width of the screen. The gaps between the keys grow with the density of the screen ([0393](0393-scale-the-interface-with-the-screen-density.md)). The height did not. On a dense screen, a key of a page with many rows can be lower than its text.

## Decision

The height is 40 density-independent pixels for each row, at most half of the height of the screen. The number of rows is that of the page with the most rows. All pages then have the same height, so the space below the text field does not move.

A build without accent pages has 4 rows. The build script counts the rows of the accent page.

## Impact on the design priorities

- RAM: no change. The height is calculated at each opening.
- Flash memory: not measured. The change replaces one division with a multiplication, a function call and a comparison.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Divide the accent page in two pages when it has more than three rows. It does not change the size of the keys on the other pages.

## Consequences

The limit of half of the screen has priority. A build with all glyph sets has 5 rows. On a screen of 240 pixels in height, a key of the accent page is about 20 pixels high at 130 dots per inch and about 17 at 217 (calculated). Its text line has 18 pixels.

The keyboard is lower than before when its new height is less than one third of the width of the screen. Without a density, this is a screen that is less than 264 pixels high and more than 1.5 times as wide as it is high. At 240 x 135 pixels, the keyboard is 67 pixels high and not 80. A key is then lower than its text, also on the letter pages.

On a screen without a density, LVGL uses 130 dots per inch. The keyboard is then 132 pixels high for 4 rows, if the screen has 264 pixels or more in height. It was one third of the width before, so a wide screen without a density has a lower keyboard now.

## References

- [0394. Select the on-screen keyboard layout](0394-select-the-on-screen-keyboard-layout.md)
- [`subsystems/graphics/src/on_screen_keyboard.rs`](../../subsystems/graphics/src/on_screen_keyboard.rs)
