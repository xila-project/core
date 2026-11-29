# 0225. Give each native process its own heap

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Core #721](https://github.com/xila-project/core/pull/721))
- Crates: xila-abi-application, xila-executable, xila-native-loader
- Review trigger: A supported target cannot afford 16 bytes of metadata per allocation on 32-bit targets.

## Context

A separately linked image allocates memory through the firmware. Its heap must
be reclaimed even when cancellation abandons the native coroutine. A side table
for block metadata would allocate, and a shrinking resize could fail because of
it.

## Decision

Let the process owner supply the heap to `run_main`. Keep the heap and the host
state in one allocation off the coroutine stack. Drop that allocation on every
path: normal return, `xila_process_exit` and cancellation. Give each block an
in-band header. On 32-bit targets the header is 16 bytes: the two links of a
doubly linked list, the size and an owner tag. Keep no side table, so metadata
never allocates. The tag is the heap key XOR the block address. Free clears the
tag. A moving resize clears it before the move. Free and resize check alignment
and tag before they unlink. Interior pointers, double frees and foreign-heap
pointers then return InvalidArgument. Report an unsatisfiable allocation size
as OutOfMemory.

## Impact on the design priorities

- Each allocation carries 16 bytes of header on 32-bit targets and 32 bytes on
  64-bit targets (Core #721, 2026-11-19).
- Flash use: the owner tag replaced an earlier hash index and saved 2,710 bytes
  of text on Cortex-M and 3,348 bytes on RV32; the isolated unwrap change saved
  2,476 bytes of text and 1,026 bytes of read-only data on Cortex-M, and 660
  bytes of text and 2,185 bytes of read-only data on RV32. Setup: Rust 1.97.0
  release builds of `xila-abi-application` with the network feature, sums of
  `.text*` and `.rodata*` from `size -A` on the ABI archive before firmware
  linking: 124,186 and 8,417 bytes on Cortex-M4F, 142,432 and 9,947 bytes on
  riscv32imac (Core #721).
- The doubly linked list keeps free and resize constant time. Processor time is
  not measured.
- Metadata never allocates, so a shrinking resize cannot fail because of it.
- Cancellation reclaims the heap with the process, because the owner drops it
  from the host side.

## Alternatives that were rejected

Reject a side table for block metadata, because it allocates and adds a failure
path. Reject the hash index, because the owner tag is smaller (see the
measurements above). Reject relying on unwinding the abandoned coroutine.

## Consequences

The heap is an opaque capability that the process owner drops after all native
execution ends. Misuse detection reads through the pointer like a C allocator,
which suits trusted native code. It cannot catch a freed block whose memory a
later allocation reused.

## References

- [Startup table and per-process heap](https://github.com/xila-project/core/pull/721)
- [Runtime-loadable native executables](https://github.com/xila-project/core/issues/334)
- [Heap implementation](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/src/heap.rs)
- [Process runner](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/src/runner.rs)
- [Process heap in the ABI README](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/README.md#process-heap)
