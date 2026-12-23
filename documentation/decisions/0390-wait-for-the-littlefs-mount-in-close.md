# 0390. Wait for the LittleFS mount in a close

- Status: Proposed
- Date: 2026-12-22
- Source: Recorded ([Core #1343](https://github.com/xila-project/core/issues/1343))
- Crates: `xila-little-fs`
- Review trigger: A board closes files from an executor that preempts another executor, or the block device of a mount waits for work of another executor.

## Context

LittleFS keeps a pointer to each open file and directory. A close removes it. The synchronous operations of the mount use `try_lock` and return `WouldBlock` when the mount is busy. The virtual file system frees the handle after a close, also after an error. A close that returned `WouldBlock` therefore left a pointer to freed memory in LittleFS. One executor cannot cause this, because a call into LittleFS does not await. Two executors can.

## Decision

A close spins until the mount lock is free. All other synchronous operations still return `WouldBlock`. No caller can close from a context that preempts a holder of the mount on the same core.

## Impact on the design priorities

- RAM: none.
- Flash memory: one loop. The size probe of continuous integration gives the total.
- CPU time: no cost with one executor. With two, a close can spin for the duration of one call into LittleFS.
- Security and stability: LittleFS cannot keep a pointer to a freed handle.
- Maintainability: one function for the two close operations.

## Alternatives that were rejected

- An asynchronous close: destructors call `close`, and a destructor cannot await.
- A list of handles to close later: it needs memory for each mount, a close cannot report its error, and the data stays uncommitted until the next operation.
- Keep the handle allocated after a failed close: it leaks memory, loses the data of the file, and prevents the recovery of [0328](0328-reload-littlefs-after-rename-failure.md).
- `task::block_on` on the mutex: it also spins, and it adds a future.

## Consequences

A close in the wrong context stops the device instead of corrupting memory. The block device of a mount must not depend on work of an executor that can close a file of this mount: the holder would wait for that work while the close spins.

## References

- [LittleFS mount](../../libraries/little_fs/src/file_system.rs)
