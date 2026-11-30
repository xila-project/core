# 0209. Keep C library thread state in the coroutine

- Status: Accepted
- Date: 2026-11-20
- Source: Recorded ([Core #768](https://github.com/xila-project/core/pull/768))
- Crates: xila-abi-application, xila-stackful
- Review trigger: A C library feature needs thread-local data that the current coroutine cannot supply.

## Context

Several native threads can share one executor thread. Conventional executable
thread-local storage would require the loader and switch code to manage another
thread pointer.

## Decision

Keep ELF thread-local storage disabled in picolibc. Store state such as `errno`,
`strtok` and `rand` per coroutine. Run native threads cooperatively on the
owning process executor.

## Impact on the design priorities

- The base coroutine provides four inline storage slots without an extra
  allocation (Core #691); the process later got eight generation-tagged pointer
  keys (Core #768).
- Picolibc with thread-local storage disabled measured 48 bytes of static RAM
  on ESP32-S3 (Core #686 probe, 2026-11-19).
- Flash use and processor time are not measured.
- Each coroutine has its own error and library state.
- Core uses one mechanism for native thread-local state.

## Alternatives that were rejected

Reject ELF thread-local storage for the static executable format: the loader and
the switch code would have to manage another thread pointer, and the SDK refuses
any image with a `PT_TLS` segment (Core #758). A process-wide `errno` cell would
mix errors between its coroutines (Core #768 gives each coroutine its own).

## Consequences

The SDK builds picolibc with threading support. A program cannot link an image
that requires a `PT_TLS` segment.

## References

- [Thread-local storage plan](https://github.com/xila-project/core/issues/686)
- [Cooperative threads and C state](https://github.com/xila-project/core/pull/768)
- [Thread and POSIX contract](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/sdk/README.md)
