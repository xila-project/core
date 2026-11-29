# 0030. Provide a reusable file picker with bounded directory pages

- Status: Accepted
- Date: 2026-10-26
- Source: Recorded ([Pull request 539](https://github.com/xila-project/core/pull/539))
- Crates: `graphics`
- Review trigger: A measured directory workload exceeds the picker's memory or latency budget.

## Context

Several applications need the same file and directory dialogs. Large directories must fit on devices with limited RAM.

## Decision

Use one LVGL file picker class for open, save and directory selection. Browse a bounded page at a time. Resolve access with the caller's VFS credentials.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Reading all entries into widgets would make memory use grow with directory size. Creating a file during save validation would change storage before confirmation.

## Consequences

The picker displays up to 16 entries per page. Entry paths are bounded to 1,023 UTF-8 bytes so the interface cannot truncate them ([pull request 539](https://github.com/xila-project/core/pull/539), 2026-10-26). A save selection returns a path without creating or truncating a file.

## References

- [Issue 435](https://github.com/xila-project/core/issues/435)
- [`subsystems/graphics/src/file_picker.rs`](../../subsystems/graphics/src/file_picker.rs)
