# 0217. Allow allocation of coroutine stacks in always-accessible memory

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded ([Core #895](https://github.com/xila-project/core/pull/895))
- Crates: xila-stackful
- Review trigger: Measured stack allocations exceed the capacity of always-accessible memory on a supported device.

## Context

On some devices, a flash write disables the cache that serves external memory. A
coroutine stack in that memory would become inaccessible.

## Decision

Keep the global allocator as the default. Let the platform register a stack
allocator that returns memory that stays accessible during flash writes. Store
the matching deallocation function in each stack.

## Impact on the design priorities

- A stack stores one deallocation function pointer. The selected memory region
  must have space for the entire stack.
- Flash use is not measured.
- Allocation copies the hook before it calls the allocator. Processor time is
  not measured.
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
- [Stack allocation contract](https://github.com/xila-project/core/blob/9192cac4/libraries/stackful/README.md#stack-allocation-and-psram)
