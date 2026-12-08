# 0360. Yield to the executor during long file system operations

- Status: Accepted
- Date: 2026-12-08
- Source: Recorded ([Core #1134](https://github.com/xila-project/core/issues/1134))
- Crates: `xila-virtual-file-system`, `xila-abi-application`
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
    chunks.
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
  `uninitialize`, `shutdown_storage`, `unmount_all`, and `File::close` do not
  yield. Every loop that closes files already opens, reads or writes them, and
  keeping `File::close` as a direct forward avoids storing a second copy of the
  88-byte by-value `File` inside an asynchronous state machine.

## Impact on the design priorities

Setup: Core size probe ([0344](0344-link-a-core-size-probe.md)), target
`thumbv7em-none-eabihf`, profile `release-embedded`, rustc 1.97.0 and Clang
22.1.8, measured on 2026-12-08 against Core commit `03b58f4a`. Future and
struct sizes come from `-Zprint-type-sizes` on `nightly-2026-10-12` for
`thumbv7em-none-eabihf` (`--release`) on the same commit. No number comes from
hardware.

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
| `Directory::read` | 8 | 12 | +4 |

- **RAM:** 0 bytes of static RAM and 0 bytes added to `VirtualFileSystem`.
  Removing the redundant `async fn` wrappers shrinks `File::read` and
  `File::write` by 40 bytes each, `File::flush` by 12 bytes, and
  `VirtualFileSystem::create_directory_with_permissions` by 56 bytes. Four
  small namespace futures and `Directory::read` grow by 4 bytes each for the
  yield flag.
- **Flash memory:** against `03b58f4a`, `default` shrinks by 264 bytes,
  `graphics` grows by 188 bytes (+384 bytes against the checked-in
  `baseline.json` of 717,276 bytes, within the 1,024-byte gate), and
  `multicast_dns` grows by 312 bytes (-10,656 bytes against `baseline.json`).
- **CPU time:** one relaxed byte load, addition, store and bitmask per storage
  or namespace operation, plus one executor reschedule every 8 work units or
  32 KiB. Negligible beside flash input and output times (milliseconds per erase
  or program cycle).
- **Security and stability:** every yield occurs before acquiring any lock, so
  a yielded task never blocks concurrent virtual file system access, unmount,
  or shutdown, and never increases critical-section latency. Watchdog feeds and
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
- [`subsystems/virtual_file_system/src/cooperative.rs`](../../subsystems/virtual_file_system/src/cooperative.rs)
- [`subsystems/virtual_file_system/src/operation.rs`](../../subsystems/virtual_file_system/src/operation.rs)
- [`subsystems/virtual_file_system/src/file_system.rs`](../../subsystems/virtual_file_system/src/file_system.rs)
- [`subsystems/virtual_file_system/src/file.rs`](../../subsystems/virtual_file_system/src/file.rs)
- [`subsystems/virtual_file_system/src/directory.rs`](../../subsystems/virtual_file_system/src/directory.rs)
- [`libraries/abi/application/src/iterator.rs`](../../libraries/abi/application/src/iterator.rs)
- [0012. Run Core tasks on a cooperative async executor](0012-cooperative-task-runtime.md)
- [0081. Keep synchronous VFS backend operations out of async state machines](0081-synchronous-backend-probes.md)
- [0344. Link a Cortex-M probe to check Core size](0344-link-a-core-size-probe.md)
- [0351. Supervise the executors with a hardware watchdog](0351-supervise-executors-with-a-hardware-watchdog.md)
- [0352. Resolve paths and check permissions in plain functions](0352-synchronous-path-resolution.md)
- [0354. Keep the task and account tables in sorted vectors behind a synchronous lock](0354-synchronous-task-and-account-tables.md)
