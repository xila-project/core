# 0311. Vendor LittleFS with a default Core configuration

- Status: Accepted
- Date: 2026-10-27
- Source: Recorded ([Core #551](https://github.com/xila-project/core/pull/551))
- Crates: `xila-little-fs`, `littlefs2-sys`
- Review trigger: A published binding supports the required header and target configurations.

## Context

The published bindings lacked the configuration and target support Core used:
no `LITTLEFS_CONFIG` support, no wasm32 bindings (upstream proposals
trussed-dev/littlefs2-sys#28 and #36 are still open) and no bare-metal or
RISC-V build fixes (Core #803, 2026-11-21). Consumers of the fork had to supply
the configuration header. The move into Core happened in Core #551 (merged
2026-10-27), which made the binding default to Core's
`libraries/little_fs/include/little_fs_config.h` so consumers no longer need
duplicate headers or environment configuration; `LITTLEFS_CONFIG` remains an
optional target override. Building with `LITTLEFS_CONFIG` unset was verified
from Core and from Applications, and the Core CI runs passed (Core #551).

## Decision

Keep the LittleFS sources, bindings and licenses in Core. Use Core's configuration header by default. Keep `LITTLEFS_CONFIG` available for a target that needs a different header.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. The local sources let Core maintain freestanding builds. The local copy adds upstream maintenance and carries two source variants.

## Alternatives that were rejected

Use the published binding without the required target support: rejected while
the upstream proposals are open (Core #803). Replace the local copy only after
the published release supports the required configuration and targets; the move
back is tracked in Core #803 and is also required before publishing Core crates
on crates.io, because a vendored crate named `littlefs2-sys` would shadow the
published one (Core #282).

## Consequences

Core can build LittleFS without an external header setting. The move back to a published binding remains tracked.

## References

- [Core-owned LittleFS configuration](https://github.com/xila-project/core/pull/551)
- [Vendored source revision](../../libraries/littlefs2_sys/XILA.md)
- [Upstream replacement work](https://github.com/xila-project/core/issues/803)
- [Upstream proposal: LITTLEFS_CONFIG and wasm32 bindings](https://github.com/trussed-dev/littlefs2-sys/issues/28)
- [Upstream proposal: LittleFS v2.11.3 update](https://github.com/trussed-dev/littlefs2-sys/issues/36)
- [Xtensa configuration header conflict](https://github.com/xila-project/core/issues/743)
- [Freestanding bare-metal builds](https://github.com/xila-project/core/pull/603)
- [RISC-V -march and -mabi in the vendored build script](https://github.com/xila-project/core/pull/801)
