# 0329. Restrict the LittleFS string stub to bare metal

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Core #933](https://github.com/xila-project/core/pull/933))
- Crates: `xila-little-fs`
- Review trigger: The bare-metal C support library provides the required symbol.

## Context

A global `strcpy` symbol in the LittleFS wrapper can replace the host C library's implementation for other libraries in the process. Bare-metal builds still need the symbol.

## Decision

Export the wrapper's `strcpy` only when `target_os = "none"`. Let hosted builds use the system C library.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. Symbol inspection confirmed absence on the host and presence on the tested Cortex-M target. Hosted builds no longer replace the process-wide C library symbol.

## Alternatives that were rejected

Export the same stub on every target. The linker can select that stub for unrelated hosted code.

## Consequences

Bare-metal LittleFS builds keep the required fallback. A host directory-listing regression exercises the C library path.

## References

- [LittleFS C stubs](../../libraries/little_fs/src/stubs.rs)
- [Hosted symbol collision](https://github.com/xila-project/core/issues/929)
