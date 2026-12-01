# 0083. Share one bounded file browser component

- Status: Superseded by [0339](0339-file-browser-list-and-grid.md).
- Date: 2026-11-30
- Source: [Pull request 969](https://github.com/xila-project/core/pull/969). The date must be the UTC merge date.
- Crates: xila-graphics, executable/graphics and abi_application/graphics enable `file_browser`.
- Review trigger: a target with less than 256 KB RAM or a directory larger than the paging limit

## Context

File selection and file exploration used separate user interface implementations. The picker stored one bounded page, while the native file manager stored every directory entry. Large directories could exhaust device memory.

## Decision

Use one `graphics::FileBrowser` component for open file, save file, choose folder and browse modes. Keep one model and one view. The component is behind the `file_browser` Cargo feature of `xila-graphics`.

- The view is a virtual list. It has a pool of row objects: the rows that the list height shows, plus one. Two spacers give the list the height of the whole page. The pool size comes from the browser size at creation and after each size change.
- The model reads directory pages of 16 entries through the caller task, in `(sort key, name)` order. One page costs one directory scan. The page buffer has the capacity of one page and stays sorted. Forward, it keeps the 16 smallest entries after the boundary entry. Backward, it keeps the 16 largest entries before the boundary entry. The scan also counts the entries outside the page, which gives the page offset and tells whether more entries follow. When the list scrolls to an end of the page, or the keypad focus moves past one, the model loads the page that continues it.
- Rows show an icon and the name, and in the regular layout the size or the modification date. Screens narrower than 320 pixels or lower than 240 pixels use a compact layout: small font, names only, icon buttons.
- Every control and every row is in a private focus group, so a keypad or an encoder reaches all of them. Enter opens, Escape goes up one directory and cancels a picker at the root.
- The sort order applies to the full directory. Names break ties for every sort key. A change of the sort order shows the first page.

## Impact on the design priorities

RAM uses bounded row and page storage for every directory size. Flash removes the duplicate native file manager view. CPU time increases when a page is read: each page reads the full directory once. Security and stability keep the caller task for every file system operation. Maintainability improves because picker and explorer behavior share one component. Measured on 2026-11-30: an open browser without a home directory uses 25,494 B for 10 entries, 25,176 B for 128 entries and 25,176 B for 500 entries. The Refresh control adds one toolbar button. The Home control exists only when the caller supplies a home directory, and adds 873 B: the File Manager browser uses 26,367 B for 10 entries and 26,049 B for 128 and 500 entries. One event handler for each part, which filters the event codes, uses 1,111 B less than one handler for each event code. The WT32-SC01 Plus image is 7,264 bytes smaller.

## Alternatives that were rejected

Keeping the native file manager list was rejected because its memory use grows with directory size. Exposing the full explorer to WebAssembly guests was rejected because picker modes are the guest API boundary.

## Consequences

The native file manager becomes a thin host of the browse mode. Picker callers use the renamed component. New folder is supported. Rename, delete, copy and move remain future actions.

## References

- `subsystems/graphics/src/file_browser.rs`
- `subsystems/graphics/src/file_browser/model.rs`
