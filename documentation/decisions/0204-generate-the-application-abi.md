# 0204. Generate the native interface from XilaSystemTable

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Core #721](https://github.com/xila-project/core/pull/721))
- Crates: xila-abi-application, xila-sys
- Review trigger: A supported guest language cannot consume the generated interface.

## Context

Separately linked programs cannot resolve firmware function names at their link
step. Independent declarations can also put function pointers in different
slots.

## Decision

Use the Rust `#[repr(C)] XilaSystemTable` structure as the source of truth for
signatures and slot order. Supply the table in `XilaStartup.system_table`. Generate the C
header, stubs, slot snapshot and Rust declarations. Keep a size and version in
the table.

## Impact on the design priorities

- The table adds no per-slot allocation to each process.
- The table occupied 164 bytes on both 32-bit targets (Cortex-M4F and
  riscv32imac) in Rust 1.97.0 release builds with the network feature enabled
  (Core #721, 2026-11-19).
- A call uses a function pointer. Per-call processor time is not measured.
- Disabled services keep their slots and return `XILA_STATUS_UNSUPPORTED`.
- Generation keeps guest declarations in the same order as the host.

## Alternatives that were rejected

Issue #334 proposed an `abi.toml` specification. The merged implementation uses
the Rust structure directly, so one source generates the C header, the stubs, the
slot snapshot and the Rust declarations, and CI checks that the generated files
are up to date (Core #684, Core #721). Direct symbol imports would bind
applications to firmware exports.

## Consequences

The table and startup block can grow by adding fields at the end. The current
loader note and table use the Xila major and minor version. The coordinated Xila
version policy is a workspace decision.

## References

- [Original proposal](https://github.com/xila-project/core/issues/334)
- [Single-source scope](https://github.com/xila-project/core/issues/684)
- [Startup table and generated C interface](https://github.com/xila-project/core/pull/721)
- [Generated Rust interface](https://github.com/xila-project/core/pull/772)
- [Core version integration](https://github.com/xila-project/core/pull/810)
- [Current table](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/src/api.rs)
