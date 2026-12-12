# 0364. Keep a memory reserve for LVGL and report its assertions

- Status: Proposed
- Date: 2026-12-12
- Source: Recorded ([Core #1136](https://github.com/xila-project/core/issues/1136))
- Crates: `xila-graphics`
- Review trigger: LVGL gains a way to report a failed allocation to the caller, a board needs a different reserve than 16 KiB, or the executor refuses calls that a program needs when memory is short.

## Context

LVGL checks every allocation with `LV_ASSERT_MALLOC`, before its own NULL
checks. The default assertion handler is an endless loop. A failed allocation
therefore hangs the graphics task while it holds the graphics lock, and every
other graphics user blocks too. The NULL branches in Core never run.

A host test with a memory manager that refuses all growth showed the hang in
object creation (`lv_obj_create`), in a style change (`lv_obj_add_style`) and
in drawing (`lv_refr_now`). In the LVGL 9.6.0 source, about 200 call sites in
the core, the widgets, the drawing code and the fonts assert an allocation.
Many of them use the block without a NULL check. Some paths
handle NULL without an assertion, for example the property array of a style
(`lv_style_set_prop`), so the assertion covers only a part of the failures.
Disabling the assertion (option 1 of the issue) would turn the hang into a
read or write at address 0. On a microcontroller that address is often
valid, so the damage would be silent.

Programs drive most of the allocation: a WebAssembly program or a native
program creates objects and sets text and styles through the graphics call
executor.

## Decision

1. Replace the handler. `LV_ASSERT_HANDLER` calls `xila_lvgl_assertion_failed`,
   which panics with a message. The panic path reports the failure. The
   device can restart. The state is lost, as with the watchdog of
   [Core #1110](https://github.com/xila-project/core/issues/1110), but the
   report names the cause and the task does not hold the lock for ever.
2. Refuse a call before LVGL runs. The executor checks the free memory before
   each call that may allocate. If the free memory is below the reserve, the
   call stops with `ResourceLimit` and has no effect. The reserve is the
   smaller of 16 KiB and an eighth of the memory that LVGL manages. Calls that
   only read or release always run, so a program can free memory and retry.
   A constructor that returns NULL, because an LVGL check that has no
   assertion failed, also ends as `ResourceLimit`, not as `NativeFailure`.
   The generator lists these calls by name (`*_get_*`, `*_is_*`,
   `object_delete`, `object_remove_*`, `dropdown_close`, `window_pop_event`,
   `window_wait_event`).

The check uses `lv_mem_monitor`. With the system allocator it reads the total
free memory of the heap. With the fixed pool it reads the free memory of the
pool.

## Consequences

- A program cannot take the last 16 KiB. Rendering and the rest of the system
  keep it. A program on a board with little memory sees `ResourceLimit` before
  the system fails.
- The check is not a guarantee. Another task can take memory during a call,
  and one call can need more than the reserve, for example a large shadow or
  layer in drawing. These failures reach the panic of decision 1.
- The Rust API of the graphics crate (`Window::create` and the other creation
  functions) does not check the reserve. It is the API of trusted code.
- A replacement `lv_conf.h` must define the same handler, or LVGL keeps its
  endless loop. The headers in `config/lvgl` of Platforms and Applications are
  replacements of this kind. They need the same change.
- The flash cost is measured in the pull request.

## Alternatives

- **Disable the assertion.** The caller would not see an error. The NULL
  checks are incomplete, so LVGL would use address 0. Rejected.
- **Leave the handler and rely on the watchdog.** The watchdog
  ([Core #1110](https://github.com/xila-project/core/issues/1110)) turns the
  hang into a reset, but the report does not name the cause. Kept as the last
  defence.
- **Jump out of LVGL with `longjmp`.** This would return an error from every
  call site. The jump skips the Rust frames between the executor and LVGL.
  These frames hold values with destructors, and LVGL calls back into Rust.
  LVGL structures stay half built at the point of the jump. Nothing proves
  that LVGL is usable afterwards. Rejected.
- **Hold an emergency block that LVGL uses after a failure.** The call could
  finish and report an error afterwards. The block needs its own allocator and
  costs RAM, the first design priority. A drawing call needs an unbounded
  amount. Rejected.
