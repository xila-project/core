# 0210. Start native Rust support with no_std

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Core #687](https://github.com/xila-project/core/issues/687))
- Crates: xila-abi-application, xila-sys
- Review trigger: The SDK can ship a compatible position-independent Rust sysroot.

## Context

Rust's prebuilt libraries for the bare-metal targets do not provide the
position-independent code required by this loader: the target specifications
use a static relocation model (Core #687, 2026-11-19). A full Rust standard
library port needs a target for Xila.

## Decision

Ship generated `xila-sys` bindings and an optional startup runtime. Use a pinned
nightly compiler and `build-std` to build the required position-independent
libraries from source. Defer the full standard library port.

## Impact on the design priorities

- Firmware RAM, flash and processor impact are not measured. The example guest
  images were measured: stripped release builds with the pinned nightly and LLD
  22 (llvm-size) gave an 8,872-byte ELF on x86_64 Linux and a 6,224-byte ELF on
  Cortex-M4F (Core #772, 2026-11-20), and 5,587 bytes of text plus 256 bytes of
  data and 4 bytes of BSS on riscv32imac (Core #774, 2026-11-20).
- Rust applications use the same startup and version checks as C applications.
- Bindings come from Core's table. The SDK supplies the link contract.

## Alternatives that were rejected

Defer shipping a prebuilt position-independent Rust sysroot: it stays open in
Core #687 while the pinned nightly with `build-std` works. Defer porting `std`
until the lower-level interface is available: a `target_os = "xila"` port needs
changes to the standard library's own source, tracked in Core #688.

## Consequences

The SDK supports Rust `no_std` images on its documented Rust targets. The
dedicated `std` target remains future work. Issue #688 proposes adapting the
existing standard library to use the POSIX layer.

## References

- [Rust no_std plan](https://github.com/xila-project/core/issues/687)
- [Future standard library port](https://github.com/xila-project/core/issues/688)
- [Generated xila-sys](https://github.com/xila-project/core/pull/772)
- [Rust static linking contract](https://github.com/xila-project/core/pull/774)
- [Rust build contract](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/sdk/README.md)
