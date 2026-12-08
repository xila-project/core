# 0360. Yield to the executor during long file system operations

- Status: Accepted
- Date: 2026-12-08
- Source: Recorded ([Core #1134](https://github.com/xila-project/core/issues/1134))
- Crates: `xila-virtual-file-system`, `xila-abi-application`, `xila-graphics`
- Review trigger: A single synchronous backend call (such as a LittleFS free-block scan on a large, nearly full microSD card or a storage format) exceeds a board watchdog timeout, or measured cooperative yield overhead regresses flash throughput.

## Context

Storage backends such as LittleFS and the memory file system finish every
operation synchronously ([0081](0081-synchronous-backend-probes.md)), and the
virtual file system never yielded to the cooperative executor
([0012](0012-cooperative-task-runtime.md)). A long loop of file, directory or
path operations therefore ran as a single executor pass. Affected loops include
the shell `cp` command, factory reset ([0348](0348-factory-reset-and-password-recovery.md)),
temporary directory cleanup, package installation, file system image seeding,
the console file transfer responder ([0347](0347-transfer-files-over-the-console.md)),
and native C or Rust applications that copy files or walk directories through
the application ABI.

While that single pass ran, no other task on the executor could make progress
(graphics, network, shell), and the watchdog supervisor of
[0351](0351-supervise-executors-with-a-hardware-watchdog.md) could not advance
its heartbeat or feed the hardware watchdog, causing the board to reset.

Any solution must satisfy four constraints:

1. Never yield while holding a virtual file system, task, user or storage lock.
2. Keep the synchronous path resolver ([0352](0352-synchronous-path-resolution.md))
   and synchronous task and account tables ([0354](0354-synchronous-task-and-account-tables.md))
   free of new asynchronous state machines.
3. Never deadlock callers that drive virtual file system futures with
   `task::block_on` (for example `SynchronousFile::open`, `core::fmt::Write for File`,
   and `wasm32` host bindings).
4. Respect Xila's design priorities: zero added RAM where possible and minimal
   flash growth on 32-bit targets.

## Decision

Place one lock-safe cooperative yield budget inside `VirtualFileSystem`
(`subsystems/virtual_file_system/src/cooperative.rs`).

- **Budget state.** `VirtualFileSystem` holds a one-byte `YieldBudget`
  (`portable_atomic::AtomicU8`) next to `writes_frozen`, fitting inside
  existing struct padding. It adds 0 bytes to `VirtualFileSystem` and 0 bytes
  of static RAM.
- **Work-unit accounting.** Asynchronous operations charge work units before
  they acquire any lock or invoke a storage backend:
  - `1` unit for each asynchronous namespace read or write operation (in
    `VirtualFileSystem::read_file_systems` and `write_file_systems`), each
    asynchronous `Directory::read`, and each asynchronous `File::flush` on a
    regular file or block device.
  - `ceil(bytes / 4096)` units, clamped to `1..=8`, for each asynchronous
    `File::read`, `File::read_at`, `File::read_until`, `File::write`, and
    `File::write_at` on a regular file or block device. The 4,096-byte block
    matches the erase block of internal flash memories that Xila supports.
  - Pipes and character devices are not charged because they already suspend
    when empty or full.
  - `File::write_to_path` bounds each internal `File::write` slice to
    32,768 bytes (one full budget) so a single large write yields between
    chunks. Its first write, which follows the truncation, is not charged
    and cannot yield.
  - `xila_directory_iterator_next` in `xila-abi-application` suspends on
    `Directory::read` when called inside a native coroutine, matching
    `xila_file_read` and `xila_file_write`.
- **Yield mechanism.** When the counter crosses a multiple of `YIELD_UNITS = 8`,
  the operation wakes its own waker (`context.waker().wake_by_ref()`) and
  returns `Poll::Pending` once before taking any lock or starting the backend
  call. The counter update uses a relaxed load, wrapping addition, and relaxed
  store instead of an atomic read-modify-write instruction, avoiding a critical
  section on targets without native atomic read-modify-write instructions (such as
  `riscv32imc`). A lost increment across concurrent executors delays at most
  one yield by one operation.
- **Skipped yields stay due.** A yield gives the other tasks a pass only when
  an executor polls the operation. `task::block_on` (and
  `stackful::suspend_on` outside a coroutine) polls with a waker that has a
  null data pointer and polls again at once, so a `Poll::Pending` there only
  wastes a poll. When the waker has a null data pointer, the operation does
  not return `Poll::Pending`. It moves the counter to one unit before the next
  multiple of 8 instead, so that the next charged operation yields. Without
  this, a loop in which every boundary falls on a charge made under
  `task::block_on` never yields. `File::close` runs its close through
  `task::block_on`, so a loop of `File::open` and `File::close`, of empty
  `File::write_to_path` calls or of small `File::read_from_path` calls gave
  the peer task 0 passes in 1,000 iterations for some start values of the
  counter. A unit test checks that `task::block_on` keeps a null data
  pointer, because the detection depends on it. Embassy executor wakers point
  to their task and are never null.
- **No yield under the graphics lock.** Other tasks wait for the graphics lock
  with `task::block_on` (`Manager::synchronous_lock`, `lock_function_sync`,
  `with_lvgl_sync`, and destructors in Applications). If the holder of the
  lock yielded, such a wait on the same executor would spin forever. The
  graphics guard therefore holds a `virtual_file_system::YieldSuppression`, a
  zero-size value that counts in a static byte. While one exists, yields are
  skipped and stay due, as under `task::block_on`. File operations under the
  graphics lock then behave as they did before this decision. The count is
  global, so tasks that do not hold the lock also skip their yields while
  the lock is held. The lock is held only briefly outside the cases in
  [applications#389](https://github.com/xila-project/applications/issues/389).
- **No timer or `task::yield_now()`.** Returning a self-waking `Poll::Pending`
  ends the current Embassy executor pass so `ExecutorHeartbeat` advances and
  every other ready task runs. Under `task::block_on`, the polling loop polls
  the future again immediately and completes without deadlocking, including on
  `wasm32` where `task::yield_now()` relies on a JavaScript `MessageChannel` or
  a 10 ms WASI timer.
- **Future layout and code size.** `operation::{read, read_until, write, flush}`
  return `poll_fn` futures directly instead of wrapping `poll_fn` inside an
  `async fn`, and store the `pending_yield` flag in the existing padding of
  `Guard`. `YieldThen::poll` and `VirtualFileSystem::{read_file_systems,
  write_file_systems}` are marked `#[inline(never)]` so LLVM does not duplicate
  the yield and lock polling code into callers. The thin forwarding wrappers
  `create_directory`, `get_statistics_for_task`, `get_link_statistics_for_task`,
  and `check_create_file_access` return their inner future directly, and
  `create_directory_with_permissions` calls a shared synchronous helper
  `create_directory_locked` after acquiring the namespace write lock, keeping
  nested state machines and dead home-provisioning branches out of
  `task::block_on` callers such as the graphics file browser.
- **Excluded paths.** `SynchronousFile` direct probes, `is_mount_point`,
  `uninitialize`, `shutdown_storage` and `unmount_all` do not charge.
  `File::close` charges one unit through `close_with_reference`, but it runs
  under `task::block_on`, so it never yields itself: a yield that falls due
  there moves to the next charged operation. Keeping `File::close` as a
  direct forward avoids storing a second copy of the 88-byte by-value `File`
  inside an asynchronous state machine.

## Impact on the design priorities

Setup: Core size probe ([0344](0344-link-a-core-size-probe.md)), target
`thumbv7em-none-eabihf`, profile `release-embedded`, rustc 1.97.0 and Clang
22.1.8. The first flash table records the initial implementation measured on
2026-12-08 against Core commit `03b58f4a`. The pull request was later based on
`b35b8dca`. The second flash table records the review fixes against the
rebased implementation.

Future and struct sizes use `-Zprint-type-sizes` on `nightly-2026-10-12` for
`thumbv7em-none-eabihf` (`--release`). The table shows the final sizes after
the review fixes. No number comes from hardware.

| Probe variant | Flash baseline (`baseline.json`, bytes) | Flash before (`03b58f4a`, bytes) | Flash after (bytes) | Delta vs `03b58f4a` (bytes) | Static RAM before (bytes) | Static RAM after (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `default` | 174,196 | 174,172 | 173,908 | -264 | 140 | 140 |
| `graphics` | 717,276 | 717,472 | 717,660 | +188 | 1,220 | 1,220 |
| `multicast_dns` | 200,852 | 189,884 | 190,196 | +312 | 144 | 144 |

| Type or future | Before (bytes) | After (bytes) | Delta (bytes) |
| --- | ---: | ---: | ---: |
| `VirtualFileSystem` | 176 | 176 | 0 |
| `File::read` / `File::write` | 120 | 80 | -40 |
| `File::read_with_offset` / `File::write_with_offset` | 104 | 64 | -40 |
| `File::flush` | 28 | 16 | -12 |
| `File::close` | 96 | 96 | 0 |
| `File::write_to_path_inner` | 656 | 656 | 0 |
| `File::read_from_path_inner` | 648 | 648 | 0 |
| `VirtualFileSystem::open_with_root` | 472 | 472 | 0 |
| `VirtualFileSystem::remove_with_root` | 208 | 208 | 0 |
| `VirtualFileSystem::close_with_reference` | 64 | 64 | 0 |
| `VirtualFileSystem::create_directory_with_permissions` | 92 | 36 | -56 |
| `Directory::close` | 136 | 136 | 0 |
| `VirtualFileSystem::rename_with_root` | 100 | 104 | +4 |
| `VirtualFileSystem::create_directory_with_root` | 76 | 80 | +4 |
| `VirtualFileSystem::get_statistics_for_task_with_follow_with_root` | 60 | 64 | +4 |
| `VirtualFileSystem::open_directory_with_root` | 60 | 64 | +4 |
| `Directory::read` | 8 | 8 | 0 |

The review fixes (skipped yields stay due, the suppression under the graphics
lock, the uncharged first write of `File::write_to_path`) were measured on
2026-12-08 with the same probe, rustc and Clang, against Core commit
`1be0b73e` (the first version of this change):

| Probe variant | Flash before (`1be0b73e`, bytes) | Flash after (bytes) | Delta (bytes) | Static RAM before (bytes) | Static RAM after (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: |
| `default` | 174,044 | 174,012 | -32 | 140 | 140 |
| `graphics` | 717,744 | 717,768 | +24 | 1,220 | 1,224 |
| `multicast_dns` | 190,348 | 190,420 | +72 | 144 | 144 |

The suppression count is one byte of `.bss`. It is absorbed by alignment in
`default` and costs 4 bytes in `graphics`. `tools/size_probe/baseline.json`
records these sizes. `Directory::read` uses a `poll_fn` future of 8 bytes.
`YieldThen` keeps 8 bytes: the budget reference replaces the flag and its
padding beside the 4-byte lock future.

- **RAM:** 0 bytes added to `VirtualFileSystem`. 1 byte of static RAM for the
  suppression count (4 bytes after alignment in the `graphics` probe), which
  prevents a deadlock under the graphics lock.
  Removing the redundant `async fn` wrappers shrinks `File::read` and
  `File::write` by 40 bytes each, `File::flush` by 12 bytes, and
  `VirtualFileSystem::create_directory_with_permissions` by 56 bytes. Four
  small namespace futures grow by 4 bytes each for the yield flag.
- **Flash memory:** in the initial measurement against `03b58f4a`, `default`
  shrank by 264 bytes, `graphics` grew by 188 bytes, and `multicast_dns` grew
  by 312 bytes. The initial `graphics` result, 717,660 bytes, was
  384 bytes above `tools/size_probe/baseline.json`, within the 1,024-byte gate.
- **CPU time:** one relaxed byte load, addition, store and bitmask per storage
  or namespace operation, plus one executor reschedule every 8 work units or
  32 KiB. Negligible beside flash input and output times (milliseconds per erase
  or program cycle).
- **Security and stability:** every yield occurs before acquiring any lock, so
  a yielded task never blocks concurrent virtual file system access, unmount,
  or shutdown, and never increases critical-section latency. File operations
  do not yield under the graphics lock, so they cannot deadlock a task that
  waits for that lock with `task::block_on`. Watchdog feeds and
  peer tasks progress throughout long copies, directory walks and removals.
- **Maintainability:** all budget logic lives in one internal module
  (`cooperative.rs`) instead of being duplicated across every caller loop.

## Alternatives that were rejected

- **Yield in each caller loop (Option 1 of Core #1134).** Simple for existing
  loops, but every new loop across Core, Applications and Platforms must
  remember to yield, and native C or Rust applications calling the application
  ABI would still starve the executor unless every application loop yielded by
  hand.
- **Yield inside the LittleFS driver or `BaseOperations`.** LittleFS
  `FileSystemOperations` and `DirectoryOperations` are synchronous
  ([0081](0081-synchronous-backend-probes.md)) and cannot return
  `Poll::Pending`. C callbacks inside LittleFS cannot suspend while holding the
  LittleFS mount mutex. Returning `Poll::Pending` from `BaseOperations::{read,
  write, flush}` would also break `SynchronousFile` callers (`read_sync`,
  `write_sync`, `flush_sync`), which translate `Poll::Pending` into
  `Kind::WouldBlock`.
- **Do not charge `File::close`.** Taking the namespace lock without a charge
  in `close_with_reference` fixes the loops with a close. It does not fix other
  charges made under `task::block_on`, for example `SynchronousFile::open`: a
  loop of `SynchronousFile::open`, `close` and one asynchronous statistics
  call still gave 0 passes for 4 of the 8 start values of the counter.
- **Do not charge synchronous paths.** Every entry point that runs under
  `task::block_on` would need an uncharged variant, and the virtual file
  system cannot see callers outside Core (Wasm host bindings, the graphics
  file browser) that drive its futures with `task::block_on`. Detecting the
  waker covers all of them in one place.
- **Keep the yield suppression in `VirtualFileSystem`.** The graphics guard has
  no reference to the virtual file system instance. A reference in the
  graphics manager costs more RAM than the static byte.
- **Call `task::yield_now()` from the virtual file system.** On `wasm32`,
  `task::yield_now()` waits on a JavaScript `MessageChannel` or a 10 ms WASI
  timer, which deadlocks synchronous wrappers that drive virtual file system
  futures through `task::block_on`.
- **Use an elapsed wall-clock timer instead of a work-unit counter.** Requires
  reading the time subsystem on every operation, adds an 8-byte timestamp field
  to `VirtualFileSystem`, and makes yield cadence non-deterministic under host
  tests.
- **Feed the hardware watchdog from the file system (Option 3 of Core #1134).**
  Hides real hangs inside storage drivers and leaves graphics, network and
  shell tasks starved.

## Consequences

- Long asynchronous loops of file reads, file writes, directory listings, file
  creations and file removals yield automatically without manual yields in
  caller code, including from native C and Rust coroutines.
- Sequences that ran in one executor pass can now be interleaved. A loop of
  file operations can let another task run between two operations. A future
  dropped after a yield (`select`, a timeout) stops between two operations.
  `File::write_to_path` truncates the file and then writes it: a buffer of at
  most 32 KiB is written without a yield after the truncation, but a larger
  buffer can yield between two 32 KiB slices. Another task can then read a
  file that holds only the first slices, and a dropped future leaves it so.
  On a board with two executors, this was already possible before.
- Holding a lock that other tasks wait for with `task::block_on` across an
  await that can return `Poll::Pending` can deadlock. The graphics lock
  suppresses the yields of file operations, so this decision adds no such
  await. Applications still hold the graphics guard across other awaits that
  can suspend, such as the asynchronous lock in Terminal's event handler.
  Destructors can also wait for the graphics lock with `task::block_on`.

  While the holder of the graphics guard is suspended, the global
  `YieldSuppression` counter remains nonzero. All tasks skip cooperative
  yields from file operations until the holder releases the guard. On the
  same executor, a long copy can then complete in one pass, as it did before
  Core #1156. [Applications #389](https://github.com/xila-project/applications/issues/389)
  tracks the work to remove suspension points under the guard.
- A single `File::read` or `File::write` call still transfers its entire buffer
  in one backend call so `O_APPEND` atomicity and regular-file transfer
  semantics do not change. Callers that transfer buffers much larger than
  32 KiB should stream in chunks (`File::write_to_path` already chunks at
  32 KiB and `File::read_from_path` reads in 256-byte chunks).
- A single synchronous LittleFS C call (such as `lfs_alloc_scan` on a large,
  nearly full microSD card or `format_block_device`) cannot yield from inside C
  while holding LittleFS's mount mutex. Board watchdog timeouts
  ([0351](0351-supervise-executors-with-a-hardware-watchdog.md)) must remain
  above the worst-case single synchronous backend call.
- Tests that manually call `Future::poll` once on a future that runs virtual
  file system operations must advance past self-waking cooperative yields
  before asserting that the future is parked on another resource.

## References

- [Core #1134](https://github.com/xila-project/core/issues/1134)
- [Platforms #361](https://github.com/xila-project/platforms/issues/361)
- [Applications #389](https://github.com/xila-project/applications/issues/389)
- [`subsystems/virtual_file_system/src/cooperative.rs`](../../subsystems/virtual_file_system/src/cooperative.rs)
- [`subsystems/virtual_file_system/src/operation.rs`](../../subsystems/virtual_file_system/src/operation.rs)
- [`subsystems/virtual_file_system/src/file_system.rs`](../../subsystems/virtual_file_system/src/file_system.rs)
- [`subsystems/virtual_file_system/src/file.rs`](../../subsystems/virtual_file_system/src/file.rs)
- [`subsystems/virtual_file_system/src/directory.rs`](../../subsystems/virtual_file_system/src/directory.rs)
- [`libraries/abi/application/src/iterator.rs`](../../libraries/abi/application/src/iterator.rs)
- [`subsystems/graphics/src/manager.rs`](../../subsystems/graphics/src/manager.rs)
- [0012. Run Core tasks on a cooperative async executor](0012-cooperative-task-runtime.md)
- [0081. Keep synchronous VFS backend operations out of async state machines](0081-synchronous-backend-probes.md)
- [0344. Link a Cortex-M probe to check Core size](0344-link-a-core-size-probe.md)
- [0351. Supervise the executors with a hardware watchdog](0351-supervise-executors-with-a-hardware-watchdog.md)
- [0352. Resolve paths and check permissions in plain functions](0352-synchronous-path-resolution.md)
- [0354. Keep the task and account tables in sorted vectors behind a synchronous lock](0354-synchronous-task-and-account-tables.md)
