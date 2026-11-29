# 0083. Share one bounded file browser component

- Status: Accepted
- Date: 2026-11-29
- Source: Recorded (implementation brief)
- Crates: xila-graphics
- Review trigger: a target with less than 256 KB RAM or a directory larger than the paging limit

## Context

File selection and file exploration used separate user interface implementations. The picker stored one bounded page, while the native file manager stored every directory entry. Large directories could exhaust device memory.

## Decision

Use one `graphics::FileBrowser` component for open file, save file, choose folder and browse modes. Keep one model and one view. Keep a fixed pool of visible rows. Read directory pages through a cursor and keep at most one page plus one look-ahead entry in memory. Sort entries by name, size or modification time when the caller requests a sort.

## Impact on the design priorities

RAM uses bounded row and page storage for every directory size. Flash removes the duplicate native file manager view. CPU time increases when a page is read or sorted. Security and stability keep the caller task for every file system operation. Maintainability improves because picker and explorer behavior share one component. Measurements are pending.

## Alternatives that were rejected

Keeping the native file manager list was rejected because its memory use grows with directory size. Exposing the full explorer to WebAssembly guests was rejected because picker modes are the guest API boundary.

## Consequences

The native file manager becomes a thin host of the browse mode. Picker callers use the renamed component. New folder is supported. Rename, delete, copy and move remain future actions.

## References

- `subsystems/graphics/src/file_browser.rs`
- `subsystems/graphics/src/file_browser/model.rs`
