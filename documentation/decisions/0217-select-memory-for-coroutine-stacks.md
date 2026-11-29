# 0217. Allow allocation of coroutine stacks in always-accessible memory

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded ([Core #895](https://github.com/xila-project/core/pull/895))
- Crates: xila-stackful
- Review trigger: Measured stack allocations exceed the capacity of always-accessible memory on a supported device.

## Context

On the ESP32 and the ESP32-S3, PSRAM sits behind the same cache as the flash, so
it cannot be reached while the flash is written; a stack there would fault. The
boards place allocations of 4 KiB and above in PSRAM first, and the ABI creates
32 or 64 KiB stacks (Core #857, 2026-11-24).

## Decision

Keep the global allocator as the default. Let the platform register a stack
allocator that returns memory that stays accessible during flash writes. Store
the matching deallocation function in each stack.

## Impact on the design priorities

- A stack stores one deallocation function pointer. The selected memory region
  must have space for the entire stack. No RAM, flash or processor measurement
  of the hook exists; validation is 10 unit tests, 1 cancellation test and 15
  runtime tests on the host, plus bare-metal checks on Cortex-M4F, riscv32imac
  and Xtensa ESP32-S3 (Core #895, 2026-11-26).
- Allocation copies the hook before it calls the allocator.
- The memory must stay accessible across flash operations and interrupts.
- The memory policy stays with the platform.

## Alternatives that were rejected

Reject requiring every stack to use the global heap. Reject looking up the
deallocator at drop time because the hook may have changed.

## Consequences

Platforms can keep executable images in external memory and allocate their
stacks in internal memory. The allocator must release the exact layout it
allocated.

## References

- [Stack memory allocation hook](https://github.com/xila-project/core/pull/895)
- [PSRAM stack problem statement](https://github.com/xila-project/core/issues/857)
- [Stack allocation contract](https://github.com/xila-project/core/blob/9192cac4/libraries/stackful/README.md#stack-allocation-and-psram)
