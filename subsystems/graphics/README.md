# Graphics

Xila's graphics subsystem: it owns LVGL, the displays and input devices, the window manager and the theme.

## File browser

The `file_browser` Cargo feature provides the shared list for open file, save
file, choose folder and browse modes. Enable `file_browser_grid` to add the
grid and its toolbar button. The button shows the view it opens. The browser
remembers the last view until the system restarts.

Each tile shows a file or folder icon above its name. The grid shares the
list's sort order, selection, 16-entry directory pages and keypad or encoder
focus order. Both views support compact displays. The `xila` crate also exposes
`file_browser_grid` so a platform can enable it.

In the save mode, the browser asks "Replace the file?" before it selects an
existing file. The question is a modal dialog, so `file_browser` enables
`modal_dialog`. The browser stays `Pending` while the question is open. Cancel
has the focus first and returns to the browser, which keeps the typed name.

Enable `file_browser_actions` for a native application that needs row actions.
Call `enable_actions` in a graphics session. In Browse mode, a long press on a
row records `BrowseAction::Entry` with the absolute path. A short click or the
select key on a file records `BrowseAction::Open`. A directory opens in the
browser. A long press or a drag that scrolls the list does not open a file. The
browser sends `READY` to the parent. Call `take_action` after the event. The
same interface returns a name from `request_name`, which drops an action that
the client did not take. The client owns the menu and the file operations.

## Modal dialog

Enable `modal_dialog` in `xila-graphics` or `xila` for short
confirmations. Use `modal_dialog::Dialog::create` in a graphics session.
Pass a title, message and one to three button labels. The last button is
the main action. Set `DialogOptions::destructive` when that action can
remove data. `DefaultButton` supplies translated labels for common actions.

Use `get_status` in a graphics session or `wait` outside the graphics
lock. The result is a zero-based button index or cancellation. The close
button, Escape, Backspace and parent deletion cancel a pending dialog.
Use `reset` to reuse the dialog. Use `delete` to release it before the
parent closes. The parent owns the dialog even after the caller drops
its reference.

Use `set_message` to change the message of a pending dialog, for example to
show the progress of an operation. The buttons keep their focus.

Use `InputGroup::create` and `InputGroup::delete` to manage keypad and
encoder focus groups. The dialog and file browser restore a device's
previous group while that group is live. A deleted or unmanaged group
gives the default group. Devices with no prior group stay unassigned.
Deleting the file browser releases its focus group before LVGL deletes
its children. A dialog that had saved this group restores the default
group when the dialog closes.

## Screen idle

The `screen_idle` Cargo feature dims and turns off the screen backlight after a
period without input. It needs a screen with brightness control
(`device::screen::SET_BRIGHTNESS`); other screens ignore it. Build and run
rules:

- The appearance record holds `dim_seconds` and `off_seconds`
  (`appearance::ScreenIdle`). Zero for a timeout never dims or never turns the
  backlight off, and both timeouts are zero by default. A build without the
  feature keeps the values in the record and ignores them.
- `Appearance::apply` and `Manager::set_screen_idle` set the timeouts. The
  graphics loop checks the idle time after each LVGL timer handler. When both
  timeouts are zero, the loop skips the idle clock read and timeout check.
  This feature adds no task, timer or wake-up.
- After `dim_seconds` the backlight goes to a quarter of the chosen level, not
  below `MINIMUM_BRIGHTNESS`. After `off_seconds` it goes off. A value of
  `off_seconds` below or equal to `dim_seconds` turns it off without dimming.
- A press, a key, a pointer move or a wheel step counts as input. The first
  input while the screen is dimmed restores the level and reaches the
  interface. The first input while the backlight is off restores the level and
  does not reach the interface: the rest of that touch or key press is also
  withheld.
- `Manager::set_brightness` while the backlight is dimmed or off keeps the
  level for the wake.
- `Manager::get_screen_state` returns `ScreenState::Awake`, `Dimmed` or `Off`.

## Software renderer formats

LVGL links blend code for each pixel format that its software renderer can
draw. [`include/lv_conf.h`](include/lv_conf.h) turns off each format that
Xila does not draw itself. These formats stay on:

| Format | Drawn by |
|---|---|
| `RGB565_SWAPPED` | Displays with swapped bytes. |
| `RGB565` | Displays, and layers without transparency. |
| `ARGB8888` | Layers with transparency (also `clip_corner`, bar indicators and scale labels) and screenshots. |
| `A8` | Drop shadows, rotated glyphs and transformed `A8` images. |

A Cargo feature adds each other format. Enable it on a board that draws
images, canvas buffers or layers in that format. The `xila` crate forwards
each feature as `graphics_<feature>`.

| Cargo feature | LVGL format |
|---|---|
| `software_draw_rgb565a8` | `RGB565A8`, also a rotated or scaled object without transparency |
| `software_draw_rgb888` | `RGB888`, also horizontal gradients of rectangles and triangles. Vertical gradients work without it |
| `software_draw_xrgb8888` | `XRGB8888`. `rendering_xrgb8888` enables it |
| `software_draw_argb8888_premultiplied` | `ARGB8888_PREMULTIPLIED`. LVGL also uses it for antialiased transformed `ARGB8888` layers |
| `software_draw_l8` | `L8` |
| `software_draw_al88` | `AL88` |
| `software_draw_i1` | `I1` |

A draw that needs a format without its feature draws nothing. The build
reports no error.

A replacement `lv_conf.h` must keep each `LV_DRAW_SW_SUPPORT_<FORMAT>` option
behind `#ifndef`. The build fails when a header sets an option to `0` without
the guard and its feature is on.

## Pointer wheel

Enable the `pointer_wheel` Cargo feature on platforms with a mouse wheel.
Each notch moves the first scrollable widget under the pointer, or its
nearest ancestor that can scroll in that direction, by up to 42 pixels.
Core uses the current pointer position. If the wheel scrolls during a press,
LVGL cancels the press so the release cannot activate a row that changed
during the scroll. If the wheel cannot scroll, the press can still click.

Drivers report vertical steps in `InputData::wheel_delta`. Use a positive
value for wheel up and a negative value for wheel down. Normalize pixel
input to steps and saturate the accumulated count to the range of `i16`.
Report the current position and actual button state with the step count.
Consume each count once, return zero on idle reads and keep queued button
transitions in order.

When hit testing finds no widget or no widget can scroll in that direction,
the display emits `LV_EVENT_ROTARY`. A display callback can read the signed
step count with `lv_event_get_rotary_diff`. The shell can use these steps
for navigation.

With the feature off, Core ignores the wheel delta and keeps the same
input payload layout.

## Glyph sets

The build generates six fonts (Montserrat in the four sizes of
`XILA_FONT_SIZES`, Unscii 8 and 16) for one glyph set. The glyph set is the union of:

- printable ASCII and the shared punctuation: no-break space, `« » ° ‘ ’ ‚ “ ” „ • … €`, U+2013 and U+2014 (dashes);
- the alphabet of the selected locale (`EMBEDDED_I18N_LOCALE`) and of each
  fallback locale in `[package.metadata.i18n]`;
- the alphabet of each enabled glyph set feature;
- every character of the selected Core catalogs (and of the catalogs under
  `XILA_FONT_CATALOG_ROOTS`) and of the localized date and time names.

An alphabet is the letters of a language, not its whole Unicode block. A
board enables a glyph set feature only for text outside its locale, such as
file names or network names in another language. The `xila` crate forwards
each feature as `graphics_<feature>`.

| Cargo feature | Letters and signs outside ASCII |
|---|---|
| `glyphs_french` | `À Â Æ Ç È É Ê Ë Î Ï Ô Œ Ù Û Ü Ÿ` and lower case |
| `glyphs_german` | `Ä Ö Ü ß` and lower case |
| `glyphs_spanish` | `Á É Í Ñ Ó Ú Ü ¡ ¿ ª º` and lower case |
| `glyphs_italian` | `À È É Ì Í Î Ò Ó Ù Ú` and lower case |
| `glyphs_portuguese` | `À Á Â Ã Ç É Ê Í Ó Ô Õ Ú ª º` and lower case |
| `glyphs_polish` | `Ą Ć Ę Ł Ń Ó Ś Ź Ż` and lower case |
| `glyphs_cyrillic` | U+0400 to U+045F, `Ґ ґ`, `№`, U+02BC (Ukrainian apostrophe) |

With every feature off, an English build requests 110 text glyphs.
Unscii lacks U+201A and U+201E (low quotation marks). It also lacks these
glyphs from `glyphs_cyrillic`:

- U+02BC (Ukrainian apostrophe) and U+2116 (numero sign).
- U+0402-U+0404, U+040A-U+040F, U+0452-U+0454, U+0459-U+045F and U+0490-U+0491.

Unscii also lacks U+FFFD, the replacement character. For this reason,
`shared::utf8::utf8_chunks` yields `?` for invalid UTF-8. A U+FFFD that is
part of valid text shows as the placeholder rectangle.

### Terminal coverage of other languages

A build also accepts the other locales that `embedded-i18n` knows. The terminal
font is Unscii without the GNU Unifont fill, so it can lack letters of such a
locale. This table states which letters the font file holds. It does not state
that a build accepts the locale or requests each letter. It also does not state
that the text of a language renders correctly, for example from right to left.
The build stops with `Unsupported font locale` for Finnish, Icelandic,
Slovenian, Croatian, Estonian, Latvian, Lithuanian and Catalan. A Romanian
build requests `ș` and `ț` only when a catalog uses them.

| Letters | In the terminal font |
|---|---|
| Latin letters of Czech, Danish, Dutch, Finnish, Hungarian, Icelandic, Norwegian, Swedish, Slovak, Slovenian, Croatian, Romanian, Turkish, Estonian, Latvian, Lithuanian and Catalan | All |
| Greek | All, except `ΐ` and `ΰ` |
| Hebrew letters U+05D0 to U+05EA | All |
| Vietnamese | All letters U+1EA0 to U+1EF9, and `ơ` and `ư`, are missing |
| Arabic | Some letters and the vowel marks are missing |
| Devanagari (Hindi), Thai and Hangul (Korean) | None |

Ukrainian, Belarusian, Bulgarian, Serbian and Macedonian use
`glyphs_cyrillic`. The list above gives their missing glyphs.

Chinese and Japanese builds take only the characters of their catalogs
from Source Han Sans; see [`fonts/README.md`](fonts/README.md).

LVGL draws a missing glyph as a placeholder rectangle
(`LV_USE_FONT_PLACEHOLDER`).

`XILA_FONT_SIZES` sets the sizes of the small, medium, large and extra large
font at build time, in pixels. The default is `10,14,18,28`. Give four
increasing numbers from 8 to 64. A larger size makes the text readable on a
panel with a high density and needs more flash memory. The monospace fonts
keep their sizes of 8 and 16 pixels, because Unscii is a bitmap design. With a
Chinese or Japanese locale, a large size can exceed the font format of LVGL. The
build then stops and asks for `LV_FONT_FMT_TXT_LARGE`.

The fonts have fixed symbol names that state their role, such as
`xila_font_medium`.
`include/lv_conf.h` sets that font as `LV_FONT_DEFAULT` and turns off the
LVGL built-in font. A replacement `lv_conf.h` must do the same, or
the firmware links a second font of about 14 KB.

## On-screen keyboard symbols

The page of digits and signs (`1#`) also has the backquote, the tilde, the caret
and the pipe. A shell command needs them. LVGL keeps one table of keyboard maps,
so all keyboards show this page. It has no Cargo feature.

## On-screen keyboard layouts

`Manager::enable_on_screen_keyboard` opens a QWERTY keyboard for a text area.
Its height is 40 density-independent pixels for each row of the page with the
most rows, at most half of the height of the screen
([decision 0405](../../documentation/decisions/0405-size-the-on-screen-keyboard-by-density.md)).
These Cargo features add the other layouts and the accented letters. With all
of them off, they add no code and no data. The `xila` crate forwards each
feature as `graphics_<feature>`.

| Cargo feature | Content | Also enables |
|---|---|---|
| `keyboard_azerty` | The AZERTY layout | `keyboard_accents`, `glyphs_french` |
| `keyboard_qwertz` | The QWERTZ layout, with `ä ö ü ß` on the letter pages | `keyboard_layouts`, `glyphs_german` |
| `keyboard_accents` | A key that opens the page of accented letters, on each layout | `keyboard_layouts` |
| `keyboard_layouts` | The choice of the layout. The features above enable it | |

The build makes the accent page from the [glyph set](#glyph-sets), so the page
never has a character without a glyph. To type another Latin language, enable
`keyboard_accents` and build with its locale or its `glyphs_*` feature. The page
is absent when the glyph set has fewer than two accented letters. After one
accented letter, the keyboard shows the letters again.

The layout follows the language of the build: AZERTY for French and QWERTZ for
German if the build has the layout, and QWERTY in all other cases. To let the
user select a layout, an application:

1. shows `KeyboardLayout::AVAILABLE` with `KeyboardLayout::name`, and one more
   entry for the layout of the language (`None`);
2. sets `Appearance::keyboard_layout`;
3. calls `Appearance::apply` and `Appearance::save`.

`appearance::restore_appearance` applies the saved layout at login.
`Manager::set_keyboard_layout` changes the layout without a saved preference.

The layouts apply only to the system keyboard. A keyboard that an application
creates keeps the LVGL maps. See decision record 0394.

## Debug input and inspection

Enable `input_injection` in `xila-graphics` or `graphics_input_injection`
in `xila` to send pointer and keyboard events. At startup, the graphics manager
creates an empty queue and registers a virtual pointer and keypad. It reserves
storage for 512 events the first time it queues input. If the reservation fails,
the injection returns `Error::OutOfMemory` and the next injection tries again.
Semantic clicks report this error as `out_of_memory`. The manager keeps the
devices and any reserved storage until it stops.

Enable `user_interface_inspection` in `xila-graphics` or `graphics_user_interface_inspection` in
`xila` to capture screenshots and read the UI tree. Semantic clicks require
both features. Both features are off by default.

Use `Manager::begin_screen_capture` to read the active screen, top layer and
system layer in bands of 1 to 16 rows. `ScreenCapture::next_band` returns
packed pixels in row order. The capture renders one more row above and below
each band. For a 320-pixel display, the recommended eight rows need one
6,400-byte RGB565 pixel buffer. RGBA8888 uses 12,800 bytes per buffer and can
allocate a second buffer to compose the overlays. These are the pixel buffers
only. LVGL allocates more memory to draw, in particular for layers and shadows.
Rotated or scaled edges can differ slightly from a full frame.

The capture returns `Error::OutOfMemory` when the free memory is below the
LVGL reserve (see [Running out of memory](#running-out-of-memory)) or when a
draw buffer cannot be allocated. A capture that returned an error cannot
continue.

Each call to `next_band` releases the graphics lock before it returns. A
widget change can appear in the next band. If the screen or resolution
changes, discard the partial image. Desktop callers that need one owned
RGBA8888 image can use `Manager::capture_screen`. It collects the bands
while it holds the graphics lock.

## LVGL's memory

LVGL allocates a lot of small, long-lived blocks (objects, styles, event descriptors, text). Where they come from is selected by `XILA_LVGL_MEM_POOL` in [`include/lv_conf.h`](include/lv_conf.h):

| Setting | LVGL allocates from | `lv_mem_monitor()` reports |
| --- | --- | --- |
| `XILA_LVGL_MEM_POOL=0` (default, every target) | Xila's system allocator (`LV_STDLIB_CUSTOM`, hooks in [`src/stubs.rs`](src/stubs.rs)) | the whole system heap: total, free and used percentage only |
| `XILA_LVGL_MEM_POOL=1` (opt-in) | LVGL's own TLSF allocator over one fixed pool (`LV_STDLIB_BUILTIN`) | the pool: totals, block counts, biggest free block, fragmentation and `max_used` |

The system allocator is the default: LVGL takes only what it uses, nothing is reserved on boards without a UI, and the UI can grow at peaks. The pool is for boards that can dedicate a memory region to the UI, for example PSRAM or a separate SRAM bank (place it with `LV_MEM_POOL_INCLUDE`/`LV_MEM_POOL_ALLOC` or `LV_MEM_ADR`): UI churn then neither fragments nor starves the system heap, and a UI that outgrows its pool fails in LVGL (`lv_malloc()` returns null) instead of taking memory from the rest of the system. Window event queues (see below) live inside LVGL objects, so they are part of the pool too.

Both settings are passed to the LVGL build through `LVGL_CFLAGS` (comma-separated `NAME=VALUE`), for example in the `[env]` table of a board's `.cargo/config.toml`:

```toml
[env]
LVGL_CFLAGS = "XILA_LVGL_MEM_POOL=1,XILA_LVGL_MEM_SIZE=196608"
```

| Setting | Default | Meaning |
| --- | --- | --- |
| `XILA_LVGL_MEM_POOL` | `0` on hosts, `1` elsewhere | `0` selects the system allocator, `1` the fixed pool. Force `1` on a host to measure LVGL's own usage or to run the tests against the pool. |
| `XILA_LVGL_MEM_SIZE` | `65536` (64 KiB) | Pool size in bytes, at least 2048 and a multiple of 8. By default the pool is a static array in `.bss`. |

`build.rs` preprocesses the selected C configuration with LVGL's exported compiler settings and enables `lvgl_system_heap` only for `LV_STDLIB_CUSTOM`. A compile-time assertion in `stubs.rs` checks this against the generated bindings. Overrides in a consumer header are respected too.

Cargo reads `DEP_LV_CONFIG_PATH` from the invoking workspace's `.cargo/config.toml`: Core selects `subsystems/graphics/include`, while Platforms and Applications select their respective `config/lvgl` directories. The latter headers currently select `LV_STDLIB_CUSTOM` unconditionally; to offer the optional pool, they must adopt this memory section in their own repositories. Core cannot override those consumer headers. `LVGL_CFLAGS` reaches both C compilation and bindgen through `lvgl_rust_sys`; the same exported settings compile Core's fonts.

### Placing the pool

A pool in `.bss` lives in internal RAM. To put it elsewhere (for example in PSRAM), let the platform allocate it once, when LVGL initializes, by defining in the board's `lv_conf.h` (or through `LVGL_CFLAGS`):

```c
#define LV_MEM_POOL_INCLUDE "board_memory.h"
#define LV_MEM_POOL_ALLOC(size) board_lvgl_pool_allocate(size)
```

`LV_MEM_POOL_ALLOC` must return `XILA_LVGL_MEM_SIZE` bytes, aligned to 8, that live for the whole run. Alternatively set `LV_MEM_ADR` to the pool's fixed address.

### Sizing the pool

Start from the default and measure; the right size depends on the display, the color depth and the UI, so there is no universal value. What counts against the pool:

- the objects, styles, event descriptors and text of every live window, plus LVGL's own state;
- LVGL's temporary buffers: layers for opacity, shadows and transforms, and snapshots are sized by what they draw, so the heaviest screen decides;
- the transient peaks while a screen is built or torn down, which are higher than the steady state.

The display's draw buffers are Rust allocations made when the display is created, so they are not part of the pool. System heap statistics (including the Activity app) continue to describe the system allocator. A static LVGL pool reserves RAM outside that heap; use `lv_mem_monitor` to observe its occupancy separately. A platform-allocated pool appears as one long-lived reservation in the platform allocator.

Measure the peak with `lv_mem_monitor` (available with the pool selected):

```rust
let mut monitor = graphics::lvgl::lv_mem_monitor_t::default();
unsafe { graphics::lvgl::lv_mem_monitor(&mut monitor) };
// monitor.max_used: high-water mark since lv_init(), in bytes
// monitor.total_size - monitor.free_size: in use now
// monitor.free_biggest_size / monitor.frag_pct: fragmentation of what is left
```

Open every screen and application that matters, including the largest ones, then read `max_used` and add about 25 % headroom. `max_used` approaching `total_size`, or `free_biggest_size` much smaller than `free_size`, means the pool is too small or too fragmented.

Testing the pool on a host: `mise run test:graphics-pool` runs this crate's tests with the pool forced on.

### Running out of memory

LVGL cannot recover from a failed allocation. Its assertion `LV_ASSERT_MALLOC` runs before its own NULL checks, and most call sites use the block without a check, so the NULL branches in Core never run. With LVGL's default handler (an endless loop) a failed allocation hangs the graphics task while it holds the graphics lock. Core handles this in two steps ([record 0364](../../documentation/decisions/0364-reserve-memory-for-lvgl-and-report-assertions.md)):

- **Before LVGL runs.** A call through the executor (`call::execute`, the service behind the native and the WebAssembly graphics calls) that may allocate stops with `call::Error::ResourceLimit` when the free memory is below a reserve: the smaller of 16 KiB and an eighth of the memory LVGL manages. The call has no effect. A constructor that returns NULL because LVGL's own check failed (for example when a parent cannot grow its list of children) ends the same way. The calls that read or release (`*_get_*`, `*_is_*`, `object_delete`, `dropdown_close`, `window_pop_event`, `window_wait_event`) still run, so a program can free memory and retry. They allocate little: `object_delete` can allocate when it moves the focus. `object_remove_state` and `object_remove_flag` allocate more (style transitions, animations), so they need the reserve. The reserve keeps memory for rendering and for the rest of the system. With both allocators the free memory is a total, not the biggest block, so fragmentation can stop a call before the reserve is reached. With the fixed pool, the check walks every block of the pool on each call that may allocate.
- **When LVGL fails anyway.** `LV_ASSERT_HANDLER` in [`include/lv_conf.h`](include/lv_conf.h) calls `xila_lvgl_assertion_failed` ([`src/stubs.rs`](src/stubs.rs)), which panics with a message instead of looping. The panic path reports the failure. The Platforms boards then restart by software: Espressif boards after five seconds (with the `crash` feature they save a report, restart at once and stop after three crashes in a row), the Raspberry Pi Pico 2 W and Nano 33 BLE at once (the third crash in a row starts their bootloader), and the STM32F746G-DISCO at once. The state is lost. This happens when another task takes memory during a call, when one call needs more than the reserve (for example a large shadow or layer while drawing), and in the Rust API of this crate (`Window::create` and the other creation functions), which does not check the reserve.

A replacement `lv_conf.h` must define the same `LV_ASSERT_HANDLER`. Without it LVGL keeps its endless loop. The build script of this crate prints a `cargo:warning` when the selected header does not. The headers in `config/lvgl` of Platforms and Applications are replacements of this kind.

### Strings

LVGL releases the strings it duplicates (`lv_strdup`, `lv_strndup`) with `lv_free()`, so with the pool they are copied into the pool, not into the system heap. Memory handed to LVGL by the system allocator must never be released with `lv_free()`, and the reverse.

## Theme adjustments and light rendering

Xila uses the shadcn theme that `lvgl-rust-sys` ships, and changes two things on top of it ([`src/theme/adjustments.rs`](src/theme/adjustments.rs)). LVGL redraws a whole object when a style for one of its states comes or goes, even if nothing looks different, so two of the theme's styles cost far more than they show:

- Its state transition is also added for the pressed state. On an object that has no pressed look, such as a window, a card or a text area, every press and release then redraws the object. Xila removes that copy; the transition for the default state already covers both directions.
- Its style for pressed keys redraws the whole on-screen keyboard twice for each key. Xila removes it and colors the pressed key while it is drawn.

`Manager::set_rendering_mode(RenderingMode::Light)` further reduces what the theme costs on a slow display bus or processor. It is off by default; a platform selects it once, before it creates the interface. Selecting `RenderingMode::Default` again gives every object the theme's look back. In light mode:

- State changes show in one frame instead of a 150 ms transition.
- The scrolls that LVGL animates take one frame: scrolling to a position or an object, settling on a snap point, returning from an overscroll. Scrolling under the finger stays, and its momentum covers the same distance in half the frames on a display that renders slower than LVGL's animation timer runs.
- The end of a scroll does not redraw the scrolled object: the scrollbar keeps one opacity.
- A modal backdrop does not dim what is behind it.
- Lists and tables do not clip their children to their rounded corners, which takes two intermediate ARGB8888 buffers for each redraw.

The theme has no shadows or gradients, and the mode keeps its rounded corners and the half-transparent look of disabled controls, which LVGL draws without an intermediate layer. `src/theme/adjustments/tests.rs` renders fixed pointer scenarios on a 480×320 display and prints what each of them redraws with the theme alone, with the fixes and in light mode: run it with `--nocapture`, in a release build to compare render times.

### High contrast palette

The `high_contrast` Cargo feature (`graphics_high_contrast` in `xila`) adds a
high contrast palette for the light mode and one for the dark mode. It is off by
default. With the feature off, the build adds no code and no static data, and
refuses a saved appearance record that has the high contrast bit. The palettes
make no claim of conformity to any accessibility standard.

- `Appearance::high_contrast` selects the palette. It replaces the primary and
  secondary colors and keeps the saved preset indices. Bit 3 of byte 4 of the
  16-byte `XAP3` appearance record stores it.
- `Manager::update_high_contrast_theme` applies the palette and saves nothing.
  Code that changes the theme of a running display must call it in place of
  `Manager::update_theme` while `high_contrast` is `true`.

Text and borders reach at least 7:1 in RGB888 and RGB565, also on hovered and
pressed controls, with these exceptions:

- `input` is the border of the inputs, the surface of the control keys of the
  on-screen keyboard, and the track of a switch that is off. The key text
  reaches at least 6.4:1. The borders and the switch knob reach at least 3:1.
- The dark destructive button reaches 5.97:1 when hovered and 4.46:1 when
  pressed. The dark destructive badge reaches 3.99:1.
- Disabled controls reach 1.8:1 to 5.5:1.
- The scrollbar reaches 2.3:1 or more. The border of a hovered checkbox reaches
  2.3:1.
- Fills that carry no text, such as tracks and the selected option of a list,
  reach 1.1:1 to 1.4:1 against their surface.

The test in `src/theme/high_contrast.rs` calculates these ratios from the color
mixes of the theme. Nobody measured them on a screen.

`invalidation::get_invalidated_class_name` names the class of the object behind an invalidated area, for rendering telemetry.

## Window events

Each window has a fixed event ring with `WINDOW_EVENT_QUEUE_CAPACITY` (16) regular slots and one slot reserved for `CloseRequested`. The ring lives inside the window object and requires no allocation. An event holds one payload, a key (`Event::key()`) or a pointer position (`Event::pointer()`), so a slot is 16 bytes on a 32-bit target. The window handles widget creation and deletion internally and never queues hover, drawing, hit test, invalidation or layout notifications. The rest falls in five tiers, from the least to the most important:

| Tier | Events | Coalesced |
|---|---|---|
| Low | the scroll family (`Scroll`, `ScrollBegin`, `ScrollThrowBegin`, `ScrollEnd`), `Refresh`, `Create`, `Insert`, `Delete` and the filtered notifications | no |
| Transient | `Pressing`, `LongPressedRepeat` | yes |
| Character | `Key` of a character (`Key::Character`) | no |
| State | `ValueChanged`, `SizeChanged`, `StyleChanged` | yes |
| Lifecycle | everything else: `Pressed`, `Released`, `PressLost`, the clicks, `LongPressed`, `Key` of a named key (`Enter`, arrows...), `Focused`, `Defocused`, `Ready`, `Cancel`, `Custom1`, `Custom2`... | no |

A close request uses its reserved slot and keeps its place in arrival order. Further close requests merge into the pending request until the consumer takes it. `Manager::send_window_close_request` reports an error if the window identifier is invalid or delivery fails.

Overflow policy for regular events:

1. A transient or state event replaces the queued event of the same kind and target, wherever it is, and moves to the back with the latest data ("latest wins"). It never moves across a lifecycle event of its own target, so the event order of a press is kept: a value change queued before a `Released` or a named `Key` of its widget stays, and the newer one is queued after it. The match ignores the input device, so the moves and value changes two devices make on one widget merge into the latest one: consumers read the widget's current state, and events do not carry their device, which would cost a word per slot. A burst therefore never drops the last value, size or style change of a widget: a resize survives any number of scroll events.
2. If the ring is full, the arrival evicts the oldest low event, or else the oldest transient event, or else the oldest character, or else the oldest state event, but never an event more important than itself. A character does not evict a character, so the queue keeps the first ones of a burst. Lifecycle events are never evicted or reordered. An arrival that finds nothing to evict is rejected. A barcode reader or an injected text can thus send more characters than the queue holds, and the following `Enter` still arrives ([decision 0459](../../documentation/decisions/0459-let-typed-characters-give-up-their-slot.md)). A consumer that needs the whole text reads it from the text widget.
3. Presses are followed per input device: LVGL passes the device with every press event, a device presses one widget at a time, and it may end the press on another widget (a keypad releases on the widget focused at that time). A `Pressed` event is queued only if the ring keeps room for the rest of its press: four slots, enough for `Released`, `ShortClicked`, `SingleClicked` (or `DoubleClicked`, `TripleClicked`) and `Clicked`, for `LongPressed`, `Released` and `Clicked`, or for `PressLost`. Other lifecycle events cannot take that room, so the end of an accepted press always gets in. If the `Pressed` event is rejected, the rest of that press is dropped too: the queue never drops a `Pressed` event while keeping the end of its press. LVGL itself may still deliver an end to a widget that never got `Pressed`: after a drag onto another widget without press lock, or for a keypad released on a newly focused widget.
4. The reservation is given back as the press ends: at `Clicked` or `PressLost`, or else when LVGL never ends the press. Such presses are ordinary: an encoder long press that leaves edit mode, a keypad whose focus moved to another window during the press, a widget disabled while pressed, an input device reset or deleted mid-press. Each would keep four slots, so the window forgets a press as soon as LVGL shows it is over: when its device is released (and not being read), deleted or reset, checked whenever a `Pressed` event arrives and whenever the consumer pops an event; at the next press of the same device; at the next press of any device after a release without a click (a scroll); and when the pressed widget is deleted. Forgetting a rejected press is safe too: a released device has already sent the end that the queue dropped. `Window::discard_events_for_target` removes a widget's events but keeps its press events, except moves and repeats, with a null target, so that the end of a press never arrives without its `Pressed`. Press events sent by code, without an input device, are queued by tier only.
5. Up to four devices are followed at once. A fifth pressing at the same time makes the queue forget the oldest accepted press (only its reservation is lost), or else the oldest rejected press, whose end could then get through.

`OwnedWindow::dropped_event_count` counts every evicted or rejected event. Losses are logged at most once per second (`LOSS_REPORT_INTERVAL`, in LVGL ticks) with the number lost since the previous report, both when events are pushed and when the consumer pops them, so a consumer that never empties the queue keeps getting periodic summaries.

The reserved slot adds one `Option<Event>` to each window. Check the layout on
the target when budgeting RAM.

## Window ownership

A window has one owner, its `OwnedWindow`. Drop takes the graphics lock if it is free. If the lock is busy, drop queues the window for deletion when a session next drains deferred work. `OwnedWindow::close().await` waits for the lock and deletes the window before returning. `OwnedWindow::delete(lv)` deletes it during a session.

- The window class is `ChildrenOnly` in lvgl-rust's external class policy: safe code can build and delete a window's content, but the safe layer refuses to delete, clean away, own, reparent or reorder a window or anything that contains one. Core's other classes (the file picker) are fully protected.
- The owner's event and icon methods require the session token. The owner does not expose references to the window or its LVGL object. `register_waker` and `wake_up` access only the atomic waker and can run without a session.
- Taking ownership of a raw window (`OwnedWindow::from_raw`) and changing the window parent (`Manager::set_window_parent`) require `unsafe`.

Code that takes a window out of its owner (`OwnedWindow::into_raw`, as the Wasm host does) becomes its owner and deletes it once, under the graphics lock.

An event's target may have been deleted, by safe code too, after the window queued the event. `Event::is_target` compares addresses. To use the target, `Event::find_target_in(root)` returns it only once found in `root`'s live tree; never keep a target otherwise.

## LVGL bindings (lvgl-rust)

Graphics builds LVGL 9.6 through `lvgl-rust-sys`, using `include/lv_conf.h`.
The header holds only the options whose value differs from the default of LVGL.
Core's LVGL header disables animated images, arc labels, image buttons,
menus and tables. No bundled application or guest call creates these widgets.
A consumer that supplies its own header controls which native widgets it links.

The existing `graphics::lvgl` module keeps the raw API and Xila helpers.
Allocator hooks, locale fonts and the shadcn theme remain owned by Core.
Use the `lvgl-rust` crate for the safe API.

### Safe sessions

Use `manager.with_lvgl(|lv| { /* safe LVGL calls */ Ok(()) }).await?`,
or `with_lvgl_sync` in synchronous code. The private guard implements
`LvglAccess` using the same mutex as `Manager::lock`; views cannot escape
this closure. Store a `Handle<W>` across calls and resolve it in each session.
Code that already holds a `GraphicsGuard` can use `guard.with_lvgl(|lv| ...)`.
Create windows and look up, move or close them inside the session. Use the
same session for a lookup and any raw operation on the returned object.
Retry window creation after a screen transition if it returns `AlreadyInUse`.
Raw calls that delete or move objects must never overlap safe views.
Do not call raw `lv_init`, `lv_deinit`, or change object IDs.

### Call executor

The native and WebAssembly transports share the executor in `graphics::call`.
A frame contains a `u32` call identifier, a `u32` argument count, up to seven
transport words, and a result address. The
[public catalog](bindings_generator/src/abi.rs) assigns the identifier,
signature, result kind and feature group. The generator rejects a change to
a frozen entry and keeps retired identifiers reserved. It also checks the
frozen public LVGL constants at build time.

| Value | Width |
| --- | --- |
| Unsigned scalar, count or opaque handle | `u32` |
| Status or signed scalar result | `i32` |
| Address | Transport word |

A handle of zero denotes absence. Wider transports zero-extend unsigned
values and sign-extend signed values. The executor checks both encodings.
Addresses are live pointers in native code and linear memory offsets in
WebAssembly. Output fields use little-endian bytes.

Call `abi_information` (identifier `0xf032`) before using graphics. The
16-byte record contains `size: u32`, `major: u16`, `minor: u16`, and
`features: u64`, in that order. Major version 1 starts at minor version 0.
Feature bit 0 enables graphics. Feature bit 1 enables the file picker.
The query reports build features before display lookup. Check the major
version, minimum minor version and required feature bits before use.

A minor version can append fields to the record. The query needs a buffer
of at least 16 bytes, the size of the first version. It writes the part of the
record that the buffer holds. `size` and the required count give the
complete size. Accept a larger size and use the fields that you know.
A runtime with no graphics transport returns `Unsupported`. An enabled
transport can return `Unavailable` for operations that need a display.

**Output buffers.** Before any write or graphics mutation, the executor
checks the entire advertised capacity and every scalar output. Nonempty
outputs must be disjoint from each other and from input bytes the call
still needs. Invalid or overlapping spans return `InvalidMemory` and
leave outputs unchanged. A zero capacity permits a null buffer.
For a valid short buffer, `BufferTooSmall` writes only the required count
to a separate `u32`. Success writes the value and count and leaves extra
capacity unchanged. String counts include the terminating NUL. Retry
reads the current value. Other failures leave outputs unchanged.

**Events.** `window_pop_event` (identifier `0xf033`) takes the window,
record version, output buffer, capacity and required count address.
Version 1 uses this layout.

| Byte offset | Type | Field |
| --- | --- | --- |
| 0 | `u16` | Record size, 32 |
| 2 | `u8` | Record version, 1 |
| 3 | `u8` | Presence flags. Bit 0 is target, bit 1 is key, bit 2 is pointer. |
| 4 | `u32` | Event kind |
| 8 | `u32` | Target handle |
| 12 | `u32` | Key code |
| 16, 20 | `i32` | Pointer x and y relative to target content |
| 24, 28 | `i32` | Target content width and height |

A clear presence bit means its fields are zero. A deleted, moved-out or
foreign target is absent. Navigation keys keep their LVGL values.
Character bytes use the range `0x100` through `0x1ff`. Pointer fields
contain the values captured when the event occurred. A short or invalid
buffer leaves the event queued. An empty queue returns `End` and leaves
outputs unchanged. Each pointer value is in the range of a signed 16-bit
integer. A larger value takes the nearest limit of the range.

`window_wait_event` (identifier `0xf034`, added in minor version 1) takes
the window handle and a timeout in milliseconds. A timeout of zero checks
the queue once and returns `Ok` or `End` without waiting. `u32::MAX`
waits without a time limit. Suspending transports use
`graphics::call::register_event_waker` inside a session to check the
queue and register the task waker atomically, then wait on
`task::wait_for_wake`.

`object_set_text_role` (identifier `0xf035`, added in minor version 2) sets
the shadcn theme text role of a label or container whose labels inherit the
role. Accepted values match `lv_theme_shadcn_text_t`: `0` (default) through
`10` (code). Unknown values return `InvalidValue` and leave the object
unchanged. The theme provides no text roles for success, warning or chart
series colors. `object_set_theme_error` also accepts labels, applying the
theme's destructive text color.

`execute` takes the graphics lock synchronously for one call. A cooperative
caller waits for the lock and calls `execute_locked`. `State::release_locked`
takes the same guard to delete the process's objects.

**State.** Each process owns a `State`: the sorted array of its live handles (the ID LVGL keeps in each object's own `id` field) and a sorted side table for what LVGL borrows from the host (button maps, grid descriptors, canvas buffers). A handle from another process, or of a deleted object, fails as `InvalidHandle`. Dropping the `State` deletes what the process still owns while holding the graphics lock. If the lock is busy, the next session deletes the objects and releases the side table. The free observer releases side data when LVGL deletes an object, such as the children of a deleted parent.

**Retained maps and line points.** Button maps have a 16 KiB limit per process, until [xila-project/core#1052](https://github.com/xila-project/core/issues/1052) sets the resource policy. The charge includes the native pointers, text, alignment padding and both allocations during replacement. Deleting a widget releases its map charge. Line points use signed pixel coordinates from `-LV_COORD_MAX` to `LV_COORD_MAX`. Encoded percentages and other values outside this range return `InvalidValue`.

**Percentages.** The `percentage` call accepts signed 32-bit values from `-268435455` to `268435455`. A 64-bit caller must sign-extend the value. The call returns `InvalidValue` for other encodings or values outside this range.

**Parents.** The parent of a new object must be of one of these kinds: a window, a plain object (a tab page is one), a card, a tile, a button, a list or an arc (it has no internal parts). Other parents fail as `InvalidHandle`. Many LVGL widgets keep internal parts and find them by child index or read every child as a part: the roller takes child 0 as its label, and the tileview reads each child as a tile. An extra child makes LVGL read the wrong object, for example when it deletes the widget (xila-project/core#993). Tabviews, tileviews and lists add their pages and rows through their own calls.

**The call table is generated.** `build.rs` runs `graphics_bindgen::executor` over the catalog and the ABI declaration in `graphics_bindgen::abi`, the same declaration that generates the guest bindings. The catalog is parsed from the bindings `lvgl_rust_sys` already generated for the build target (its `BINDINGS` build metadata), so building graphics runs no second LVGL bindgen pass and builds no host copy of LVGL. The output is the `Function` enum, a packed table of IDs, argument counts and result kinds, and one `match` on the call. Constructors and scalar setters and getters expand into calls of a few shared helpers; custom adapters call a named handler; everything else falls through to the handwritten match in `call/handlers.rs`. To add a call, declare it in `abi.rs` and write a handler only if no generated shape fits.

### Wasm host integration

Applications' Wasm host is a thin transport over the executor: it hands the guest's linear memory over as a `LinearMemory` and keeps one `call::State` per VM. Native executables reach the same executor through `xila_graphics_call`, the one graphics slot of the native ABI (`libraries/abi/application`), whose transport reads host pointers in place and scans strings with a bound; its `State` lives in the process's host-owned state and is allocated by the first call. The SDK's `xila/graphics.h` and `xila_sys::graphics` bindings are generated by `graphics_bindgen::guest` from the same declaration, with the names and types of the Wasm guest API. What follows is what the executor relies on from `lvgl-rust`.

Each process keeps its own table of handles and gives the caller the IDs, never raw pointers, like file descriptors (see lvgl-rust's
`host-several-clients` guide). Resolve every ID through the table of the process that sent it; an ID from another process, or of a deleted object, fails
as `Dead`. Insert only objects the process created beneath its own private root;
shared windows and display layers stay host-owned and out of the table.

Install the single `Lvgl::set_free_observer(Some(callback))` (`free-observer`
feature) to learn about objects LVGL deletes on its own, such as children
deleted with their parent. It runs at the end of LVGL destruction, including
cascading raw deletions, and must not call LVGL or re-enter graphics: record
`Freed::handle().into_raw()` and release retained side-table data after the
LVGL work. `WidgetExt::find_handle` maps a live object back to its handle via
its object ID in O(1), without a per-object callback. At teardown, delete the
VM's root under the graphics lock and drop its table.

The registry starts with 32 static slots and grows in non-moving doubling
chunks from the global allocator; published chunks remain allocated for the
process lifetime so deferred drops can address them safely. A handle is 4
bytes, a slot 8 bytes on 32-bit targets (16 on 64-bit), plus LVGL's object-ID
pointer (4/8 bytes). Its 16-bit generation detects a stale handle until 65,536
reuses of the same slot; handles are not cryptographic capabilities. A VM's
table adds about 4 bytes per object in its own memory. The safe crate's
default remains allocation-free; Core explicitly enables `growable-registry`
and `free-observer`, without `heap`.

### Updating consumers

Consumers with a direct sys dependency must take it from crates.io, as Core does:
`lvgl_rust_sys = { package = "lvgl-rust-sys", version = "0.5.0" }` from
crates.io. Cargo allows only one package with `links = "lvgl_rust_sys"` in a
graph, so a consumer cannot keep a Git copy of the bindings once it uses a Core
that takes them from crates.io. Switch the direct dependency in the same change
that relocks Core. Keep the dependency key to preserve `use lvgl_rust_sys`
statements.
Their own `lv_conf.h` must enable `LV_USE_OBJ_ID=1`, `LV_OBJ_ID_AUTO_ASSIGN=1`, and
`LV_USE_OBJ_ID_BUILTIN=0`,
or builds must set `DEP_LV_CONFIG_PATH` to Core's `include` directory. There
must be exactly one matching config for raw bindings, LVGL, safe wrappers,
fonts, and the guest/host generator.

The guest catalog excludes the seven object-ID functions newly enabled by
this migration. Its fixture records every legacy ID from the prior sys
revision with Core's configuration; Xila helpers retain their `0xf000+` IDs.

## Design decisions

- [0003. Keep screen device contracts independent of LVGL](../../documentation/decisions/0003-independent-screen-contract.md)
- [0008. Use the LVGL C interface through generated Rust bindings](../../documentation/decisions/0008-raw-lvgl-bindings.md)
- [0015. Wake window consumers when events arrive](../../documentation/decisions/0015-window-wakeup.md)
- [0016. Give windows an LVGL class and an explicit owner](../../documentation/decisions/0016-window-class.md)
- [0024. Link only the selected font variants](../../documentation/decisions/0024-font-linking.md)
- [0356. Build the fonts for the alphabets of the board](../../documentation/decisions/0356-alphabet-glyph-sets.md)
- [0393. Scale the interface with the screen density](../../documentation/decisions/0393-scale-the-interface-with-the-screen-density.md)
- [0394. Select the layout of the on-screen keyboard](../../documentation/decisions/0394-select-the-on-screen-keyboard-layout.md)
- [0083. Share one bounded file browser component](../../documentation/decisions/0083-shared-file-browser.md)
- [0038. Bound window events and preserve complete input gestures](../../documentation/decisions/0038-bounded-window-events.md)
- [0039. Use the system heap for LVGL by default](../../documentation/decisions/0039-lvgl-heap.md)
- [0040. Encode the client owner in graphics handles](../../documentation/decisions/0040-owner-tagged-graphics-handles.md)
- [0041. Adopt typed sessions for access to LVGL](../../documentation/decisions/0041-safe-lvgl-bindings.md)
- [0042. Use process-scoped LVGL handles](../../documentation/decisions/0042-lvgl-object-identity.md)
- [0048. Treat native code as trusted in Core](../../documentation/decisions/0048-native-trust.md)
- [0052. Use one generated graphics executor](../../documentation/decisions/0052-shared-graphics-executor.md)
- [0059. Offer a light rendering mode for slow displays](../../documentation/decisions/0059-light-rendering.md)
- [0067. Require an LVGL session for access to window state](../../documentation/decisions/0067-graphics-session.md)
- [0082. Use Montserrat as the single UI font](../../documentation/decisions/0082-montserrat-single-ui-font.md)
- [0314. Bound and redact debug inspection](../../documentation/decisions/0314-bound-and-redact-debug-inspection.md)
- [0339. Add a bounded grid view to the shared file browser](../../documentation/decisions/0339-file-browser-list-and-grid.md)
