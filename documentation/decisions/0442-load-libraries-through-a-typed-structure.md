# 0442. Load shared libraries through a typed structure

- Status: Accepted
- Date: 2026-12-26
- Source: [Core #1545](https://github.com/xila-project/core/issues/1545)
- Crates: xila-abi-application, xila-native-loader
- Review trigger: most boards enable `dynamic_loading`, or a library needs an option for a lookup.

## Context

[0398](0398-share-immutable-native-libraries.md) permits a program to open a library at run time. `XilaStartup.loading` was a pointer without a type to a structure with one function. The arguments selected the operation: a handle of zero opened a library, a null name closed it, and all other calls searched for a function. The function returned zero for each error, it had no argument for options, and the structure had no size. Rust programs had no declaration of it.

A program calls this function directly, so a later version could not correct it for the programs that exist.

## Decision

`XilaStartup.loading` points to `XilaLoading`, or is null. The structure starts with its `size`, so later versions can append functions. It has three functions:

- `library_open` takes `flags`. All bits are reserved, and a value other than zero returns `InvalidArgument`.
- `library_symbol` returns `NotFound` for an unknown name.
- `library_close` returns `InvalidArgument` for a library that is not open.

Each function returns a status. A library is a number, not a pointer. The generator adds the structure to `application.h` and to `xila-sys`.

## Impact on the design priorities

- RAM: 12 bytes more on a 32-bit target for each program that a library store loaded.
- Flash memory: only a firmware with `dynamic_loading` has the functions. Not measured. The feature is off by default.
- Maintainability: the generated declarations replace a structure that C code and Rust code declared separately.

## Alternatives that were rejected

- Add the three functions to the system table. Each firmware would store 12 more bytes, and stubs for the case without the feature, also if it has no shared libraries.
- Keep one function and add arguments to it. The meaning of the call would still depend on special values.

## Consequences

- `dlopen`, `dlsym` and `dlclose` keep their behavior, which includes the texts of `dlerror`.
- Programs that use `dlopen` need a new build. There is no release yet.
