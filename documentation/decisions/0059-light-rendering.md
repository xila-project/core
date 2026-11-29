# 0059. Offer a light rendering mode for slow displays

- Status: Accepted
- Date: 2026-11-24
- Source: Recorded ([Pull request 858](https://github.com/xila-project/core/pull/858))
- Crates: `graphics`
- Review trigger: A device misses its frame budget after enabling light mode.

## Context

Repeated wide redraws can saturate a slow display link even when a visual change is small.

## Decision

Remove redundant invalidations in the default theme behavior. Offer light mode to reduce selected transitions and redraws. Let the platform select the mode.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: A host test measured 10.5 milliseconds to render a list scroll in default mode and 7.6 milliseconds in light mode.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Forcing reduced motion on every display would remove feedback from hardware that can render it at an acceptable rate.

## Consequences

The default theme retains its normal behavior where it needs redraws. Targets can trade animation for responsiveness.

## References

- [`subsystems/graphics/src/theme.rs`](../../subsystems/graphics/src/theme.rs)
- [Pull request 843](https://github.com/xila-project/core/pull/843)
