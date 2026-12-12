# 0369. Rename the application function table to XilaSystemTable

- Status: Accepted
- Date: 2026-12-12
- Source: Chosen by the maintainer on 2026-12-12 ([Core #1227](https://github.com/xila-project/core/issues/1227))
- Crates: `xila-abi-application`, `xila-sys`
- Review trigger: A better name for the table appears, or the UEFI naming stops being the model.

## Context

The structure is a table of function pointers that Xila passes to a native
program at entry through `XilaStartup.system_table`. Record 0204 generates the
C header and the Rust bindings from the Rust structure, so one rename in the
generator source updates every generated file.

## Decision

Rename the table and the names that hold it:

- the Rust structure `XilaApi` to `XilaSystemTable`, and the C type with it;
- the host static `XILA_API` to `XILA_SYSTEM_TABLE`;
- the startup block field `XilaStartup.api` to `system_table` (the field rename
  does not change the binary layout: the pointer keeps its offset);
- the SDK globals `xila_sdk_api` and `xila_sdk_fallback_api` to
  `xila_sdk_system_table` and `xila_sdk_fallback_system_table`;
- the guest runtime function `runtime::api()` to `runtime::system_table()`.

"API" names a source interface and "ABI" names the whole binary contract
(calling convention, layouts, startup block, ELF rules), so neither fits one
table. UEFI uses the same pattern and calls its table the system table
(`EFI_SYSTEM_TABLE`). Before 1.0, breaking source changes are allowed, so no
alias and no compatibility layer are kept.

## Impact on the design priorities

- RAM, flash memory and CPU time: no change. The rename touches names only; the
  binary layout and the version fields of the table and the startup block do
  not change.
- Maintainability: the name says what the structure is.

## Alternatives that were rejected

- Keep `XilaApi`: "API" suggests a source interface, not one table of the binary
  contract.
- An "ABI" name such as `XilaAbi`: "ABI" names the whole contract, of which this
  table is one part.

## Consequences

The rename changes source names only. The binary layout, the ABI version and
the symbols that the loader resolves do not change, so programs that are
already built keep working. Source code that uses the old names no longer
compiles against the new SDK. The pre-1.0 version rule allows this.

Downstream code that uses the old names: the C demonstration in Applications,
the ABI page of the website and the native Rust application template. [Core
#1232](https://github.com/xila-project/core/issues/1232) tracks these changes.

## References

- [0204. Generate the native interface from XilaSystemTable](0204-generate-the-application-abi.md)
- [The system table](../../libraries/abi/application/src/system_table.rs)
