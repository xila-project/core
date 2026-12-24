# 0411. Store one payload in a window event

- Status: Accepted
- Date: 2026-12-24
- Source: Recorded ([Core #1104](https://github.com/xila-project/core/issues/1104))
- Crates: `xila-graphics`
- Related: [0038. Keep a bounded window event queue](0038-bounded-window-events.md), [0345. Stable graphics interface](0345-stable-graphics-interface.md)
- Review trigger: An event needs a key and a pointer position, or a pointer value outside the range of `i16`.

## Context

Each window holds 17 event slots inside its object. An event held a key and a
pointer position of four `i32` values in two separate fields. LVGL gives a key
with a key event only, and Core reads a pointer position with a press event
only. No event has both. A window pays for the slots while its queue is empty.

## Decision

An event holds one payload: nothing, a key, or four `i16` values. Native code
reads it with `Event::key()` and `Event::pointer()`. `Event::pointer()` returns
`i32` values, as before. A value outside the range of `i16` takes the nearest
limit of the range. The event record of the guest interface does not change.

## Impact on the design priorities

- RAM: on `thumbv7em-none-eabihf`, a slot is 16 bytes and was 28 bytes. The 17
  slots of a window are 204 bytes smaller.
- Flash memory: not measured. The change adds two small conversions.
- Processor time: the conversions of four values for each press event.
- Compatibility: the fields `Event::key` and `Event::pointer` are now functions.

## Alternatives that were rejected

- Keep two fields with `i16` values. A slot is then 20 bytes, so a window saves
  136 bytes only.
- Allocate the queue on the heap with a size for each window. It adds an
  allocation, a failure point and code.

## Consequences

A pointer position in an object that is wider or higher than 32,767 pixels is
limited. The position is relative to the content of the object.
