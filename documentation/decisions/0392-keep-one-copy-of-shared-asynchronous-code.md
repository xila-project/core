# 0392. Keep one copy of shared asynchronous code

- Status: Accepted
- Date: 2026-12-22
- Source: Recorded ([Core #1353](https://github.com/xila-project/core/issues/1353), extended by [Core #1622](https://github.com/xila-project/core/issues/1622))
- Crates: `xila-shared`, `xila-virtual-file-system`, `xila-executable`, `xila-authentication`, `xila-graphics`, `xila-network`, `xila-local-time`, `xila-task`
- Review trigger: The compiler shares the code of an `async fn` between crates.

## Context

The compiler generates the code of an `async fn` in each crate that awaits it. In most
cases it also places this code in the state machine of the caller, so the linker cannot
merge the copies. The line tables of the WT32-SC01 Plus firmware show 8 copies of the
rename code of the virtual file system, 10 of the code that opens a directory, 9 of the
code that removes an entry and 3 of the code that launches an executable.

## Decision

`shared::future::single_copy` wraps a future together with a pointer to its `poll`
function. A function that is not generic and is not inlined creates the wrapper, so only
the crate that defines the future generates its code.

- The state stays in the future of the caller. There is no allocation.
- A function with such a wrapper returns `SingleCopy<impl Future>`. Callers await it as
  before.
- The state machine is in a private function with the suffix `_body`.
- Use it for an `async fn` that several crates await, when the copies after the first
  one cost more than about 500 bytes. A smaller function is not measured.
- A function with a type parameter passes its arguments to a function without one, which
  creates the wrapper. When its arguments permit it, it returns that future directly and
  is not an `async fn`.
- A body that never waits does not need the wrapper. `Manager::get_current_task_identifier`
  and `Manager::try_get_current_task_identifier` call an ordinary function that is not
  inlined. This costs no pointer in the state.

## Impact on the design priorities

Measured on 2026-12-22 on Core `cfe0b719`, Rust 1.100.0, in bytes (flash is `.text`,
`.rodata` and `.data`):

| Image | Flash before | Flash after | Difference | Static RAM difference |
| --- | ---: | ---: | ---: | ---: |
| WT32-SC01 Plus | 2,807,057 | 2,720,217 | -86,840 | -176 |
| ESP32-S3 generic | 1,778,813 | 1,742,793 | -36,020 | -24 |
| Raspberry Pi Pico 2 W | 342,052 | 340,920 | -1,132 | 0 |
| Arduino Nano 33 BLE | 371,484 | 370,648 | -836 | 0 |
| STM32F746G Discovery | 376,108 | 376,020 | -88 | 0 |
| Size probe, default features | 178,404 | 179,252 | +848 | 0 |

The size probe grows because only one crate awaits each function there.

The cost is one pointer in each wrapped future, and one indirect call for each poll.

### Extension of 2026-12-26

The debug information of an image with the application set of the WT32-SC01 Plus, built
for Cortex-M, shows the bodies with the most copied bytes. Measured on 2026-12-26 on Core
`12108dff`, Rust 1.100.0. Each row adds one change to the row before it, in bytes:

| Shared code | Flash | Difference |
| --- | ---: | ---: |
| Before | 1,175,880 | |
| `File::write_with_offset`, `File::read_with_offset` | 1,173,088 | -2,792 |
| `File::write`, `write_at`, `read` and `read_at` return the shared future | 1,172,072 | -1,016 |
| `File::write_line` | 1,171,896 | -176 |
| `File::write_to_path` | 1,171,352 | -544 |
| `VirtualFileSystem::open`, `open_with_permissions` | 1,170,760 | -592 |
| `VirtualFileSystem::create_directory_with_permissions` | 1,170,184 | -576 |
| `authenticate_user` | 1,169,408 | -776 |
| Identifier of the current task | 1,168,112 | -1,296 |
| `File::open` returns the opened file without a conversion | 1,167,128 | -984 |

The total is -8,752 bytes. The static RAM decreases by 4 bytes. The bytes that a shared
copy can still save decrease from 18,242 to 9,700, and the largest body has 548.

The Arduino Nano 33 BLE firmware, without the last row, decreases from 369,804 to 367,860
bytes (-1,944). Its static RAM does not change.

A state that holds a wrapped future changes by -8 to +16 bytes. In the image above, 169 of
656 states become smaller and 34 become larger. The largest state, of the `package`
command, grows from 5,024 to 5,032 bytes while the command runs.

## Alternatives that were rejected

- Return `Pin<Box<dyn Future>>`. It also gives one copy, but it allocates for each call.
  For the launch of an executable alone it saves 12,792 bytes on the WT32-SC01 Plus.
- Rely on the linker or on the merge of identical functions. The copies are already part
  of different callers when the linker sees them.
- Put `#[inline(never)]` on the `async fn`. The attribute applies to the function that
  creates the future and not to its `poll` function. Rust 1.101 applies it to `poll` too.
  [Core #1622](https://github.com/xila-project/core/issues/1622) compares both methods.

## Consequences

The drop code of the state still exists in each crate. A new function that several crates
await needs the wrapper by hand.
