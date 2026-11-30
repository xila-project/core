# 0220. Store native handle kinds in link pointer bits

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Core #920](https://github.com/xila-project/core/pull/920))
- Crates: xila-abi-application
- Review trigger: A new handle kind or target no longer fits the pointer tag contract.

## Context

The handle registry needs a kind for cleanup. One release function pointer per
handle increases memory use on small devices. The tag was the last open item of
Core #798 (2026-11-21).

## Decision

Store the kind in the two low bits of each of the two link pointers. Require the
four-byte alignment that leaves those bits clear. Keep the pointer from the
allocation. Its provenance lets cleanup access the whole allocation, including
the object after the link.

## Impact on the design priorities

- The link shrank from 12 to 8 bytes on 32-bit targets (Cortex-M4F, Core #920,
  2026-11-28). The total allocation saves 4 bytes for a handle with 4-byte
  alignment and 8 bytes for 8-byte alignment.
- Flash use and processor time are not measured.
- Compile-time checks enforce the required alignment. Cleanup still releases
  each handle once in newest-first order.
- The registry dispatches cleanup by kind in one place.

## Alternatives that were rejected

Replace each handle's release function pointer with the kind tag: the pointer
costs memory on small devices (Core #798). Reject deriving the cleanup pointer
from a reference to only the link: the raw pointer from the boxed allocation
covers the entire allocation, so cleanup reaches the handle after the link
(Core #920).

## Consequences

The two pointers hold a four-bit kind value. Adding a handle kind must preserve
the alignment and fit the encoding.

## References

- [Registry size follow-up](https://github.com/xila-project/core/issues/798)
- [Tagged link design and measurements](https://github.com/xila-project/core/pull/920)
- [Registry implementation](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/src/registry.rs)
