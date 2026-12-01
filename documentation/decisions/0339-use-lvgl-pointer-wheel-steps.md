# 0339. Pass wheel steps through the LVGL pointer device

- Status: Proposed
- Date: 2026-12-01
- Source: [Core issue 1014](https://github.com/xila-project/core/issues/1014)
- Crates: `xila-graphics`

## Context

A pointer device must report wheel steps with its position and button state.
LVGL 9.6.0 reads `enc_diff` from a pointer device. It uses the last object
that took focus on a click as the target.

## Decision

Store the signed step count in `InputData::wheel_delta` and copy it to
`enc_diff`. Core starts each device read with a zero step count. Drivers
that store pending steps clear them when they report them to Core.

The wheel is part of the existing pointer input contract. A separate Cargo
feature would give drivers different payload layouts. The field uses two
bytes that were padding. Each payload stays 10 bytes on Cortex-M, and Core
does not allocate when it transfers a wheel delta.

## Consequences

The native and browser drivers can report wheel steps through the same
device read as clicks and movement. Positive values scroll toward the top.
LVGL controls the resulting motion and applies the widget's rotary
sensitivity.

## References

- [LVGL pointer input](https://github.com/lvgl/lvgl/blob/v9.6.0/docs/src/main-modules/indev/pointer.mdx)
- [Platforms issue 306](https://github.com/xila-project/platforms/issues/306)
