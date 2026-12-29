# 0339. Add a bounded grid view to the shared file browser

- Status: Accepted. Supersedes 0083.
- Date: 2026-12-01
- Source: [Core #1021](https://github.com/xila-project/core/issues/1021)
- Crates: `xila-graphics`, `xila`
- Review trigger: A display size where an open browser exceeds the device's memory budget.

## Context

The shared file browser uses one virtual list for open file, save file,
choose folder and browse modes. Users need an icon grid that works with the
same directory pages and input devices.

## Decision

Add the `file_browser_grid` Cargo feature. It depends on `file_browser`.
The toolbar button switches views in every mode. Each browser starts in the
last chosen view in the current system session. Both views use the compact
layout below 320 pixels in width or 240 pixels in height.

Use the same item objects in both views. The grid shows an icon above the
file or folder name. The pool holds the rows that can be visible plus one
row for scrolling. It holds at least three rows where the page cap permits
and never holds more than 16 items. It does not depend on directory size.
The grid uses up to four columns. Two spacers represent the rows outside
the pool. If a whole grid page fits and another page exists, the lower
spacer provides a scroll range for touch paging.

Keep the shared directory model. Each page holds up to 16 entries. Each
directory scan uses the caller's permissions and sorts by the current
sort key, then by name. Scrolling and focus navigation move between
overlapping pages. Grid page shifts normally use whole rows to keep
overlapping entries in the same columns. The keypad and encoder visit
entries in row order. Pointer focus keeps the pressed entry bound until
release. Pointer scrolling can still load another page. Switching views
keeps the page and selection. Refresh, Home and the file operations
follow the existing model.

## Measurements

On 2026-12-01, `file_browser_memory` measured net heap bytes for an open
file picker at 480 x 320 pixels on x86-64 Linux, with LVGL using the Xila
allocator. The picker had no Home control.

| Directory entries | List only | List with grid enabled |     Grid |
| ----------------: | --------: | ---------------------: | -------: |
|                10 |  25,494 B |               26,541 B | 36,381 B |
|               128 |  25,176 B |               26,223 B | 36,737 B |
|               500 |  25,176 B |               26,223 B | 36,737 B |

The list used nine pool items and the grid used 16 in every directory.
The feature-off results match record 0083. The grid requires more RAM
because it shows more entries at once. The item and page bounds keep
memory use independent of directory size.

The 32-bit i686 Linux run used the same display and allocator.

| Directory entries | List with grid enabled | Grid |
| ---: | ---: | ---: |
| 10 | 17,161 B | 23,385 B |
| 128 | 17,099 B | 23,741 B |
| 500 | 17,099 B | 23,741 B |

The i686 measurement used a scratch copy that skipped the LittleFS
compile-time file size assertion. The i686 ABI uses different alignment
from the embedded 32-bit targets. The test used the normal allocator
and file system code.

The WT32-SC01 Plus `release-embedded` build used the ESP32-S3 Xtensa
target, Rust 1.97 and RGB565. The two builds used the same local Core
sources, Platforms revision `3a37c07a` and Applications revision
`425f74b3`. The sum of file-backed, allocated ELF sections rose from
3,793,504 B to 3,796,420 B. The feature adds 2,916 B of application flash
payload, including 2,084 B of code and 832 B of read-only data. This
measurement excludes image alignment, headers and the bootloader.

Earlier measurements kept from superseded records: the picker bounded entry
paths to 1,023 UTF-8 bytes and returned a save path without creating or
truncating a file ([pull request 539](https://github.com/xila-project/core/pull/539),
2026-10-26; 0030). The shared list browser (2026-11-30; 0083) used 25,494 B
for 10 entries and 25,176 B for 128 or 500 entries without a home directory
(Home button +873 B; one event handler per part -1,111 B; WT32-SC01 Plus image
-7,264 B).

## Consequences

The feature is off by default. A board can opt in through the `xila`
feature of the same name. The feature-off build omits the switch control,
view preference, grid layout and grid symbol.

We rejected keeping a second pool. That would retain both sets of objects
while the browser is open. We also rejected storing the preference in the
file system because it only needs to last for the current system session.
