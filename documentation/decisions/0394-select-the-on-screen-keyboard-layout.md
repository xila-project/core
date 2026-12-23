# 0394. Select the layout of the on-screen keyboard

- Status: Accepted
- Date: 2026-12-23
- Source: Recorded ([Issue 1293](https://github.com/xila-project/core/issues/1293))
- Crates: `xila-graphics`, `xila`
- Review trigger: A language needs its own letter page, such as Cyrillic, or LVGL accepts a map for one keyboard.

## Context

The system on-screen keyboard showed the English QWERTY pages of LVGL. A user of
a touch board could not type an accented letter. French and German users did
not have their layout.

LVGL keeps the keyboard maps in one table for all keyboards.
`lv_keyboard_set_map` changes that table, also for the keyboards that
applications create. The fonts hold only the glyph set of the build
([decision 0356](0356-alphabet-glyph-sets.md)), so a fixed page of accents can
show a placeholder rectangle on a key.

## Decision

- Each layout is a Cargo feature of `xila-graphics`: `keyboard_azerty` and
  `keyboard_qwertz`. `keyboard_accents` adds a page of accented letters to each
  layout. A layout enables the glyph set that it needs. With the features off,
  the keyboard keeps the LVGL pages and Core adds no code and no data.
- The build script generates the accent page from the glyph set of the build,
  so the page cannot have a character without a glyph. The page does not exist
  when the glyph set has fewer than two accented letters. The same page serves
  each language of the Latin alphabet.
- QWERTZ has `ä ö ü ß` on its letter pages. AZERTY has the accent page, because
  French has 16 accented letters and ligatures. The apostrophe takes the free
  place in its third row.
- After one accented letter, the keyboard shows the letters again.
- The pages go to the button matrix of the system keyboard, and not to the
  shared table of LVGL. A callback handles the accent keys and calls the LVGL
  callback for the other keys.
- The language of the build selects the default layout.
  `Manager::set_keyboard_layout` selects another one. The user can keep a
  choice: `Appearance::keyboard_layout` holds it in two unused bits of the
  appearance record, and the login applies it. Older records stay valid and
  follow the language.

## Impact on the design priorities

- RAM and flash memory: with the features off, the keyboard adds no byte. The
  table gives the flash memory of a probe on `thumbv7em-none-eabihf` with the
  `release-embedded` profile and the English locale, measured on `94a36505`,
  before the density scale of decision 0393 (2026-12-23). The static
  RAM is 1,264 bytes in each build. The last column compares the build with the
  one above it.

  | Build | Flash memory in bytes | Difference |
  |---|---:|---:|
  | `main` before this change | 586,468 | |
  | Features off | 586,444 | -24 |
  | French and German glyph sets | 603,428 | +16,984 |
  | and `keyboard_accents` | 605,044 | +1,616 |
  | and `keyboard_azerty` | 605,740 | +696 |
  | and `keyboard_qwertz` | 606,356 | +616 |

  The glyph sets have most of the cost, and a French or German build already has
  its own set. All the layouts and the accent page add 2,928 bytes.

- CPU time: a page change replaces the map of one widget, as before. No code
  runs when the keyboard is hidden.
- Security and stability: the pages are constant. The callback does not use an
  object after the handler of a text area runs, unless the object still exists.
- Maintainability: one table for each layout and one list of accented letters.
  A test makes sure that the list covers each Latin alphabet of the glyph sets.

## Alternatives that were rejected

- `lv_keyboard_set_map`: it also changes the keyboards of applications. Those
  keyboards do not have the callback, so the accent key would type its own
  label.
- One fixed accent page for each language: it needs a table for each
  language, and nothing keeps it equal to the glyph set.
- A list of accents after a long press on a letter: it needs a second widget and
  more RAM while it is open, and a user does not see that it exists.
- Select the layout from the locale without a Cargo feature: a French build
  for a board without a touch screen would pay for the pages.
- A separate file for the choice: it needs a second record with its load and
  save code. The appearance record already has free bits, and Settings
  already saves it.

## Consequences

- A build without the layout features accepts a record that has a layout, and
  ignores the layout. Its next save removes the choice.
- A firmware older than this record rejects an appearance record with a
  layout and uses the default appearance.
- With all six Latin glyph sets, the accent page has four rows of eleven keys.
  On a screen of 320x240 pixels, such a key is about 26 pixels wide and 18
  pixels high at 130 dots per inch, and about 24 by 15 pixels at 217 dots per
  inch. The keyboard height follows the screen width, while the gaps follow the
  density ([decision 0393](0393-scale-the-interface-with-the-screen-density.md)).
- The keyboard has no Cyrillic, Chinese or Japanese page.
- The private keyboard of the file browser, for boards without the system
  keyboard, keeps the LVGL pages.
