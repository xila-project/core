# 0320. Delete the boot splash under the graphics lock

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Core #708](https://github.com/xila-project/core/pull/708))
- Crates: `xila-bootsplash`
- Review trigger: The logo adopts a deletion interface that manages the graphics lock itself.

## Context

Rust drops function parameters after local variables. When the lock guard is
local, automatic cleanup of the boot splash can delete its logo after the guard
releases the lock: in `Bootsplash::stop` the `_lock` guard was released first
and `Logo::drop` then called the deletion function with no graphics lock held
(Core #708, merged 2026-11-19, fixes Core #705).

## Decision

Drop the owned logo explicitly inside the locked scope in `Bootsplash::stop`.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. The graphics lock protects logo deletion. The regression test checks that the lock is held when the deletion callback runs.

## Alternatives that were rejected

Take ownership of the raw graphics object and call the deletion function directly. That would distribute cleanup between the logo and the boot splash.

## Consequences

The logo owner remains responsible for its cleanup. Callers stop the boot splash through the graphics manager.

## References

- [Drop order fix](https://github.com/xila-project/core/pull/708)
- [Lock ordering problem](https://github.com/xila-project/core/issues/705)
- [Boot splash stop](../../libraries/bootsplash/src/lib.rs)
- [Lock regression test](../../libraries/bootsplash/tests/stop.rs)
