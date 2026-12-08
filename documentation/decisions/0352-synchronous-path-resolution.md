# 0352. Resolve paths and check permissions in plain functions

- Status: Accepted
- Date: 2026-12-07
- Source: Recorded ([Core #1081](https://github.com/xila-project/core/issues/1081))
- Crates: `users`, `virtual_file_system`
- Review trigger: A measured interrupt latency on a board is too long because of a lookup in the users manager, or a holder of the users manager lock needs to wait.

## Context

Path resolution and permission checks in the virtual file system never wait
for a device: the backends are synchronous ([0081](0081-synchronous-backend-probes.md)).
The functions were `async` for one reason. `users::Manager::is_in_group` took
an asynchronous read-write lock to search one set. All 21 await points of the
resolver and permission chain ended in that call.

The compiler built a state machine for each function of the chain. Each state
machine kept the resolver variables in the future of its caller. A task
future is one heap block with the size of its largest state, so a task that
opens one file kept about 1 KiB of resolver state for its full life.

No function of the users manager held the read-write lock across a wait. The
lock was asynchronous only in its interface.

## Decision

Guard the users manager with a blocking mutex
(`embassy_sync::blocking_mutex::Mutex` with `CriticalSectionRawMutex`). Each
function runs its lookup or its change in one critical section and returns.
`is_in_group` and `get_user_primary_group` are plain functions. The other
functions of the manager keep their `async` signature for now, but they do
not suspend ([Core #1118](https://github.com/xila-project/core/issues/1118)).

Remove `async` from the 12 functions of the resolver and permission chain in
the virtual file system. The public functions stay `async`: they wait for
the namespace lock, the task manager ([Core #1082](https://github.com/xila-project/core/issues/1082))
and devices that return `Pending`.

The lock is correct on every target for these reasons:

- **Exclusion.** A critical section excludes interrupt handlers and the
  executors on other cores. Core already requires the firmware to supply such
  an implementation ([0215](0215-track-the-current-coroutine-per-core.md)):
  the allocator, the Embassy executor and the state of the previous
  read-write lock use it. Host builds use the `std` implementation, which is
  a global mutex.
- **No wait while the lock is held.** The lock has no guard type. The data is
  reachable only through two private functions that take a closure. A closure
  cannot contain an await point, so the compiler rejects a holder that waits.
- **Short hold time.** A closure does map and set operations only. It does no
  input or output, writes no log and calls no other manager. The work is
  bounded by the number of registered users and groups. The functions that
  change the registry allocate their record before the critical section and
  release replaced or rejected records after it.
- **No nested use.** A closure never calls the users manager again. The
  allocator takes a nested critical section, which the contract permits.

A lookup always gives the recorded answer. It has no "lock is busy" result,
unlike a `try_read` on the previous lock, which would report "not a member"
and select the wrong permission class.

## Impact on the design priorities

Setup: size probe in `tools/size_probe`, default features, target
`thumbv7em-none-eabihf`, profile `release-embedded`, rustc 1.97.0 and the
pinned Clang 22.1.8, measured on 2026-12-07. Before is Core `1054779a`.
Future sizes come from the compiler option `-Zprint-type-sizes` on the same
build. Stack frame sizes come from the disassembly of the linked probe. No
number comes from hardware.

- RAM: 140 futures that resolve a path decrease by 904 to 1,144 bytes each.
  No future increases.

  | Future | Before (bytes) | After (bytes) |
  | --- | ---: | ---: |
  | `VirtualFileSystem::open_with_root` | 1,416 | 472 |
  | `File::open` | 1,472 | 528 |
  | `File::read_from_path_inner` | 1,592 | 648 |
  | `VirtualFileSystem::open_directory_with_root` | 1,216 | 76 |
  | `VirtualFileSystem::rename_with_root` | 1,240 | 116 |
  | `VirtualFileSystem::remove_with_root` | 1,144 | 208 |
  | `VirtualFileSystem::create_directory_with_root` | 1,104 | 92 |
  | `VirtualFileSystem::get_statistics_for_task_with_follow_with_root` | 1,088 | 76 |
  | `authentication::hash::hash_password` | 1,672 | 728 |
  | `authentication::user::authenticate_user` | 1,880 | 936 |
  | `hierarchy::create_default_hierarchy` | 1,488 | 468 |

  The users manager decreases from 48 to 32 bytes. Static RAM (`.data` +
  `.bss`) of the probe does not change.

  The resolver variables are now on the stack during one resolution, not in
  the task future. The stack frames of the deepest chain
  (`resolve_path_with_root`, `resolve_path_inner`, `resolve_pending`) are
  620 + 396 + 308 = 1,324 bytes before, as poll functions, and
  364 + 604 + 396 = 1,364 bytes after. For this chain, the peak stack use
  increases by 40 bytes.
- Flash memory: probe `.text` decreases from 182,724 to 179,028 bytes
  (-3,696). `.rodata` decreases from 5,336 to 5,332 bytes.
- CPU time: not measured. A membership lookup enters one critical section
  instead of two (acquire and release of the read-write lock), and the
  resolver no longer goes through poll functions.
- Security and stability: the permission classes do not change. Tests that
  were added before the change pin them through the public functions
  ([`permission_classes.rs`](../../subsystems/virtual_file_system/tests/support/permission_classes.rs)),
  including a final symbolic link that the caller declines to follow, and a
  threaded test checks that a lookup is exact while another thread changes
  the registry. Interrupts are masked during one lookup. The
  interrupt latency on a board is not measured.
- Maintainability: the resolver has no await points, so no state of the
  namespace can change between two of its steps.

## Alternatives that were rejected

- Keep the asynchronous resolver. It costs the RAM and flash memory above.
- Read the identity one time before resolution: each public function awaits
  the users manager, copies the groups of the caller and calls a synchronous
  resolver. The asynchronous lock stays, the copy needs a bound or an
  allocation, and a membership change during a call is not seen by that call.
  This is the fallback if the interrupt latency is a problem.
- Try the lock, then fall back to the asynchronous path. This keeps two code
  paths for one check.
- A lock without a critical section, for example a `RefCell` on a
  single-executor firmware. It is not correct with executors on several cores
  or with an executor that runs in an interrupt.

## Consequences

Code that holds the users manager lock cannot wait, log or do input and
output. A function that needs to do so must copy the data out first.

A change to the registry still allocates tree nodes inside the critical
section, and the functions that return a name, a home or a list of members
allocate their result inside it. Each is one bounded allocation. The
allocator already runs in a critical section of its own.

The remaining awaits in the public functions of the virtual file system
(the task manager and the registry locks) are a separate step
([Core #1082](https://github.com/xila-project/core/issues/1082)).

## References

- [Core #1081](https://github.com/xila-project/core/issues/1081)
- [`subsystems/users/src/manager.rs`](../../subsystems/users/src/manager.rs)
- [`subsystems/virtual_file_system/src/file_system/utilities.rs`](../../subsystems/virtual_file_system/src/file_system/utilities.rs)
- [0019. Use one polling contract for device input and output](0019-polling-input-output.md)
- [0081. Keep synchronous VFS backend operations out of async state machines](0081-synchronous-backend-probes.md)
