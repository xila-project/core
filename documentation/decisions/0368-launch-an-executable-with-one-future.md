# 0368. Launch an executable with one future

- Status: Accepted
- Date: 2026-12-12
- Source: Recorded ([Core #1084](https://github.com/xila-project/core/issues/1084))
- Crates: `xila-executable`
- Review trigger: The compiler stores the arguments of an `async fn` one time, or a launcher in Applications needs `execute` to take its path by value.

## Context

A task that launches an executable awaits `executable::execute`. The future of
`execute` is part of the future of that task. A task future is one heap block
with the size of its largest state, so the task holds the launch state for its
full life.

Three causes made this future large:

- `execute` awaited `execute_with`, and `execute_with` awaited `execute_inner`.
  Each of the three levels was a separate state machine that stored its
  arguments again.
- `execute_inner` was an `async fn`. The compiler stores each argument of an
  `async fn` two times: as a captured value and as a local of the body. The
  standard streams (`Standard<'static>`) are 272 bytes, so this cost 272 bytes
  in each state.
- The launch closure of the new task is moved through `Manager::spawn`, which
  also keeps two copies of it.

## Decision

- `execute` and `execute_with` are plain functions. They return the future of
  `execute_inner` in a thin adapter, `DiscardTask`, which drops the task
  identifier. The adapter stores only the inner future.
- `execute_inner` is a plain function that returns an `async move` block. The
  block uses its captured arguments in place, so each argument exists one time
  in its states.
- `execute` and `execute_with` take the path by reference:
  `&(impl AsRef<Path> + ?Sized)`. The launch future borrows the path. The
  future of `execute_inner` is not generic, so the compiler builds one copy of
  it for all path types.

## Impact on the design priorities

Setup: measured on 2026-12-12 on Core `56d32ab2` with `tools/size_probe`
(`thumbv7em-none-eabihf`, profile `release-embedded`, default features), rustc
1.100.0 and Debian Clang 19.1.7. Type sizes come from the compiler option
`-Zprint-type-sizes`. No number comes from hardware.

| Future | Before (bytes) | After (bytes) |
| --- | ---: | ---: |
| `executable::execute` | 2,304 | 1,296 |
| `executable::execute_with` | 1,992 | 1,296 |
| `executable::execute_inner` | 1,640 | 1,296 |

| Section of the probe | Before (bytes) | After (bytes) |
| --- | ---: | ---: |
| `.text` | 175,364 | 173,612 |
| `.rodata` | 5,644 | 5,644 |
| `.data` and `.bss` | 140 | 140 |

- RAM: A launcher task holds 1,008 bytes less for the launch. No allocation is
  added.
- Flash: The probe is 1,752 bytes smaller.
- CPU time: The wrappers do not poll a second and a third state machine.
  `DiscardTask` adds one forwarded poll.
- Security and stability: No check changes.
- Maintainability: A caller passes a reference to the path. `execute_inner`
  is a plain function with a lint exception, because an `async fn` would store
  its arguments two times.

## Alternatives

- Keep the wrappers as `async fn`. This keeps the by-value path and costs two
  state machines.
- Keep `path: impl AsRef<Path>` by value and make `execute_inner` generic over
  it. This keeps the by-value path, but the compiler builds one copy of the
  large launch state machine for each path type.
- Box `Standard` or the launch future. This adds one allocation for each
  launch. The maintainer accepted only the changes without runtime cost.

## Consequences

The path must outlive the launch future. All callers in Applications and
Platforms pass a `&str` or a reference already.

The largest state of `execute_inner` is now the await on `Manager::spawn`. That
future holds the launch closure two times. Reducing it belongs to the task
subsystem.

## References

- [Core #1084](https://github.com/xila-project/core/issues/1084)
