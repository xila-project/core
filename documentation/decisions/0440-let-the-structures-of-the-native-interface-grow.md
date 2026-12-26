# 0440. Let the structures of the native interface grow

- Status: Accepted
- Date: 2026-12-26
- Source: [Core #1543](https://github.com/xila-project/core/issues/1543)
- Crates: xila-abi-application, xila-native-loader, xila-graphics
- Review trigger: a structure of the interface needs a change that is not a field at the end, or a condition variable needs an option.

## Context

Several structures of the native interface start with a `size`, so that a later version can append fields. The code did not permit it in all places:

- the graphics information call and its Rust caller needed the exact size;
- `xila_process_spawn` and the volume statistics refused a structure that is smaller than the one of the host, and `xila_process_spawn` made a reference to the complete structure before it read the size.

`XilaMutex` had a `bool` and three bytes of padding, and `XilaLifecycle.run` took a `bool`. Programs contain `XilaMutex` by value, so its size cannot change later. Ten enumerations of `xila/graphics.h` and `XilaGraphicsState` had the width that the C compiler selects. With `-fshort-enums`, the program and the SDK could use different widths.

## Decision

- **Outputs with a size.** The host accepts each buffer that holds the first version of the structure. It writes the part that the buffer holds and reports its own complete size. A caller accepts a size that is larger than the one it knows.
- **Inputs with a size.** The host reads `size` before the other fields. It refuses less than the first version. It copies the part that the caller has, and each field that the caller does not have is zero. Zero must thus be the default of an appended field.
- **The size of the first version is a constant.** It does not follow the present size of the structure.
- **Flags.** `XilaMutex` and `XilaLifecycle.run` take `uint32_t flags`. A reserved bit returns `InvalidArgument`. `run` now returns a status for this.
- **Poll entries.** `XilaPollEntry` is an element of an array, so it cannot grow. An entry with a bit in `events` other than `XILA_POLL_IN` and `XILA_POLL_OUT` reports `XILA_POLL_NVAL`. The free bits can thus get a meaning later.
- **Enumerations.** Each enumeration in the source of the graphics bindings has `repr(u32)`, and the generator gives it the type `uint32_t` in C. A test refuses an enumeration without a fixed width.

## Impact on the design priorities

- RAM: no change of a structure. `flags` of `XilaMutex` uses the space of the `bool` and its padding. A call of `xila_process_spawn` copies 40 bytes to the stack on a 32-bit target.
- Flash memory: see the size table of the pull request.
- Security and stability: a `bool` from a program with a value other than 0 or 1 was undefined behavior in the host. A `u32` has no such values.
- Maintainability: one function checks the size of both output structures, and one writes them.

## Alternatives that were rejected

- Add `flags` to `XilaCondition`. It costs 4 bytes for each condition variable on a 32-bit target, and no option needs it. The clock is an argument of the wait.
- Give each structure a version number. The size already gives the version when fields are only appended.

## Consequences

- A field can only be added at the end. A different change needs a new function or a new major version.
- WebAssembly programs use the same graphics record. Applications must accept a longer record in its guest library.
