# 0205. Load static position-independent images into executable memory

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Core #725](https://github.com/xila-project/core/pull/725))
- Crates: xila-native-loader, xila-executable
- Review trigger: A supported target cannot allocate the contiguous executable span.

## Context

Separately built programs need a load address that the application linker cannot
know. Devices need a bounded installation step and a small relocation contract.

## Decision

Accept a target-compatible Executable and Linkable Format (ELF) image of type
`ET_DYN`. Copy loadable segments into a bounded executable memory span. Apply
only relative relocations, which adjust addresses from the mapped bases. Let
`ExecutableMemory` set target permissions and synchronize instruction and data
caches.

## Impact on the design priorities

- Installation holds the input buffer and the executable allocation. The
  installed span includes zero-initialized data, alignment and gaps.
- Phase 1 loads into RAM or PSRAM only: a static position-independent image
  accesses its data PC-relatively at link-time-fixed offsets with no dynamic
  relocations, so it cannot run from flash with a heap-allocated data segment
  (Core #334, Core #689).
- Flash use is not measured. The loader object size was measured later, with
  the lifecycle change of [0221](0221-run-declared-lifecycle-arrays.md)
  (Core #917).
- Installation uses one pass over relative relocations. Processor time is not
  measured.
- Reject interpreters, shared-library dependencies and symbol relocations. Raw
  file execution needs `native-dev` and refuses files with set-user-ID
  permission.
- The loader and SDK verifier enforce the same image contract.

## Alternatives that were rejected

Defer runtime symbol binding and execute-in-place flash images. Apply no
firmware symbol table to an application image: the loader refuses any
relocation that is not relative (Core #725). Reject images the target cannot
run before allocating: wrong `e_flags`, an alignment that is not a power of two
or above 64 KiB, more than 32 program headers, or `ET_DYN` without `PT_DYNAMIC`
(Core #725). The limit of program headers was 16 until Core #1464: a Rust
program can have 15. Shared-library dependencies with `DT_NEEDED`, hashed symbol
identifiers or `dlopen` are not implemented (Core #690).

## Consequences

Applications carry their libraries and use the startup table for host services.
The loader requires a compatible version note. `ExecutableContext` lets a caller
register file formats by their identifying bytes. The Xtensa split-bus case uses
[0216](0216-map-split-bus-xtensa-images.md).

## References

- [Static position-independent loader](https://github.com/xila-project/core/pull/725)
- [Loader scope](https://github.com/xila-project/core/issues/685)
- [Deferred flash execution](https://github.com/xila-project/core/issues/689)
- [Deferred shared-library support](https://github.com/xila-project/core/issues/690)
- [Loader contract](https://github.com/xila-project/core/blob/9192cac4/libraries/native_loader/README.md)
