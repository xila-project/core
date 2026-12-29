# 0335. Require RISC-V architecture attributes

- Status: Accepted
- Date: 2026-11-29
- Source: Recorded ([Core #925](https://github.com/xila-project/core/issues/925), [Core #926](https://github.com/xila-project/core/issues/926), [Core #927](https://github.com/xila-project/core/issues/927))
- Crates: xila-native-loader
- Review trigger: A supported RISC-V target needs extension version checks, or the loader must accept an image without build attributes.

## Context

0222 (superseded by this record; see the index) made the loader read `Tag_RISCV_arch` from `.riscv.attributes`. It accepted an image that has no such section and checked only the ELF header flags. The flags give the float ABI, RVC, RVE and TSO. They do not give atomics, multiplication or bit manipulation. An image that uses atomics could load on an `rv32imc` firmware and stop at the first illegal instruction.

The base extension set of each SDK target was written in two places: the loader build script derived it from the Rust target, and the SDK tool wrote it in Python. No check compared the two. The `link-archive` command did not read the attributes of its input objects.

## Decision

- The loader rejects a RISC-V image without a `.riscv.attributes` section with `Error::MissingRiscvAttributes`.
- The file `libraries/native_loader/riscv_targets.txt` declares the base extensions of each SDK target. The file `riscv_extensions.txt` declares the extensions that these imply. Both the loader build script and `tools/sdk/build.py` read both files.
- The loader build script fails when the extensions of a listed Rust target differ from the declaration. If the firmware adds target features with `-C target-feature`, the loader set may be larger, but never smaller.
- `link-archive` reads the architecture attribute of each input on a RISC-V target. It rejects an input without the attribute, with another base, or with an extension that the firmware lacks. It runs the same check as the SDK image verification.

## Impact on the design priorities

- RAM: no static RAM and no heap. The check reads the section in place. The stack frames of `Elf::parse` and `LoadedImage::load` do not change.
- Flash memory: +6 bytes of object code on `riscv32imac-unknown-none-elf`
  (12,617 to 12,623 bytes; release build of `xila-native-loader`, Rust 1.97.0,
  one code generation unit, compared with `origin/main`; Core #985, merged
  2026-11-29).
- CPU time: not measured. The check adds one branch on a missing section.
- Security and stability: an image without extension information no longer loads.
- Maintainability: one data file, read by the loader build script and `tools/sdk/build.py`, replaces two separate definitions.

## Alternatives that were rejected

Keep header-only validation when the section is absent: rejected because the header cannot show the extensions that the code needs. Add a compatibility mode: rejected because breaking changes are allowed before the first release. Generate the Python set from the loader build: rejected because a data file that both programs read needs no build step.

## Consequences

An image must keep `.riscv.attributes`. Do not remove the section with `strip` or the linker script. Current GNU and LLVM toolchains emit it by default. `-mno-riscv-attribute` produces images that the loader rejects.

A new SDK target needs one line in `riscv_targets.txt`. The Python tests check that the file lists every RISC-V SDK target, that it matches the `-march` option of each target, and that it matches the default features of `rustc`.

## References

- [Attribute check in the loader](https://github.com/xila-project/core/pull/917)
- [Mandatory attributes and the +6-byte measurement](https://github.com/xila-project/core/pull/985)
- [Missing-section problem](https://github.com/xila-project/core/issues/925)
- [Duplicated extension sets](https://github.com/xila-project/core/issues/926)
- [link-archive attribute check](https://github.com/xila-project/core/issues/927)
- [Loader README](../../libraries/native_loader/README.md)
