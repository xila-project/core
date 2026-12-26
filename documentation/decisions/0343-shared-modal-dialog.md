# 0342. Provide a shared modal dialog

- Status: Accepted
- Date: 2026-12-02
- Source: [Issue 1047](https://github.com/xila-project/core/issues/1047)
- Crates: `xila-graphics`, `xila`
- Review trigger: LVGL provides safe input group ownership or the dialog exceeds a board's memory budget.

## Context

Applications use a second close press or a status label for operations
that need a short confirmation. The file browser has a private focus
group. Its focus restoration checks a saved group address against the
live list. A new group can reuse that address.

## Decision

Use the optional `modal_dialog` Cargo feature. The dialog uses the LVGL
message box and backdrop. It covers the parent, including its padding.
The dialog limits its height to 90 percent of the parent. When the
message box reaches that limit, the content gets the available space
and can scroll. The footer aligns buttons at the end. Buttons before
the main action use the outline variant. The last button uses the
default or destructive variant.

The native API creates a dialog, reads its result, resets it and deletes
it in a graphics session. The caller can also wait outside the graphics
lock. The dialog copies the title, message and one to three labels.
The result is the zero-based button index or cancellation. The close
button, Escape, Backspace and parent deletion cancel a pending dialog.
The parent owns the backdrop. A completed dialog keeps its result and
hidden backdrop until reset or deletion.

The dialog and file browser share modal focus. Core creates and deletes
LVGL groups through `InputGroup`. The wrapper assigns a generation at
creation and removes it before LVGL delete callbacks run. A modal
restores a managed group only while that generation is live. A deleted
or unmanaged group gives the default group. A device delete event
clears that device's saved reference.

The `file_browser` feature enables `modal_dialog`: the file browser asks
before it gives the path of an existing file in the save mode
([issue 1616](https://github.com/xila-project/core/issues/1616)). A build
with the file browser therefore cannot leave the dialog out. An
application cannot give this protection alone, because it cannot know if
the user saw that the file exists. An image that did not have the dialog
gets about 3.1 KB of code and constants: 2,808 bytes of `.text` and 304
bytes of `.rodata` in the measurement below. The code of the question in
the file browser comes on top of this and is not measured.

## Impact on the design priorities

- RAM: The wrapper has one registry entry per live group and does not
  change LVGL structures. A modal saves only the keypad and encoder
  devices present when it opens. The dialog releases its message box
  and focus storage on completion.
- Flash memory: The Cargo feature gates the shared dialog.
- CPU time: Focus capture and restoration visit the live group list.
  The dialog allocates no memory per frame.
- Security and stability: Deletion and address reuse cannot make a
  saved generation refer to a different group.
- Maintainability: The two Core modal components share focus handling.

A linked Cortex-M4 graphics probe (`thumbv7em-none-eabihf`, Rust 1.97,
size optimization and thin link-time optimization) kept graphics
initialization, the call executor and the file browser in all three
builds. With the feature on, it also kept the dialog session API and
the asynchronous wait. The probe measured these ELF sections in bytes:

| Build | `.text` | `.rodata` | `.data` | `.bss` |
| --- | ---: | ---: | ---: | ---: |
| Baseline (`a656fcca`) | 397,928 | 109,232 | 196 | 996 |
| Wrapper, dialog off | 398,696 | 108,936 | 196 | 1,004 |
| Wrapper, dialog on | 401,504 | 109,240 | 196 | 1,004 |

The baseline links message box classes and accessors. Only the build
with the dialog links `lv_msgbox_create` and `lv_msgbox_add_footer_button`.
The group registry accounts for the eight additional bytes of static RAM.

## Alternatives that were rejected

LVGL extension data adds pointers to structures outside this feature.
A group-specific LVGL deletion hook requires a dependency change. The
Core wrapper keeps LVGL structures unchanged. It can move into
`lvgl_rust` when that crate provides safe group ownership.

## Consequences

The graphical shell must migrate to the wrapper to restore its own
groups after a modal closes. This decision excludes notifications,
WebAssembly bindings, application migrations and the elevation dialog.
The theme owns the close button appearance and description line spacing.

## References

- [Graphical shell migration](https://github.com/xila-project/applications/issues/335)
- [Safe LVGL input group ownership](https://github.com/AlixANNERAUD/lvgl_rust/issues/114)
