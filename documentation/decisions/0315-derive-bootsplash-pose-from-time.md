# 0315. Derive the boot splash pose from elapsed time

- Status: Accepted
- Date: 2026-11-10
- Source: Recorded ([Core #595](https://github.com/xila-project/core/pull/595))
- Crates: `xila-bootsplash`
- Review trigger: A logo change requires animation state that elapsed time cannot represent.

## Context

The previous boot splash advanced a shared mutable (`static mut`) part counter,
which Core #595 (merged 2026-11-10) replaced with a timeline that is a pure
function of elapsed time. The new monogram needs repeatable motion for each
arm.

## Decision

Calculate the arm and center pose from elapsed time. Use the same logo as the rest of the interface. Keep the mark's orientation and preserve its separations at rest.

## Impact on the design priorities

The timeline needs no shared mutable counter. RAM, flash memory and processor time for the timeline were not measured. Pose calculation can be tested at fixed time values.

## Alternatives that were rejected

Advance animation through a shared counter. A counter retains progress outside the pose calculation.

## Consequences

Animation callers need an elapsed time value. The logo renderer can change
without changing the timeline: Core #723 (merged 2026-11-19) replaced the bitmap
logo with graphics primitives using `set_pose` and measured the change on x86_64
(persistent bytes at 128 px: 15,705 to 318).

## References

- [Elapsed-time timeline](https://github.com/xila-project/core/pull/595)
- [Boot splash timeline](../../libraries/bootsplash/src/lib.rs)
- [Logo primitive renderer](https://github.com/xila-project/core/pull/723)
