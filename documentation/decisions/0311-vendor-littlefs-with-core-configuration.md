# 0311. Vendor LittleFS with a default Core configuration

- Status: Accepted
- Date: 2026-10-27
- Source: Recorded ([Core #551](https://github.com/xila-project/core/pull/551))
- Crates: `xila-little-fs`, `littlefs2-sys`
- Review trigger: A published binding supports the required header and target configurations.

## Context

The published bindings lacked the configuration and target support Core used. Consumers of the fork had to supply the configuration header.

## Decision

Keep the LittleFS sources, bindings and licenses in Core. Use Core's configuration header by default. Keep `LITTLEFS_CONFIG` available for a target that needs a different header.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. The local sources let Core maintain freestanding builds. The local copy adds upstream maintenance and carries two source variants.

## Alternatives that were rejected

Use the published binding without the required target support. Replace the local copy only after the published release supports the required configuration and targets.

## Consequences

Core can build LittleFS without an external header setting. The move back to a published binding remains tracked.

## References

- [Vendored source revision](../../libraries/littlefs2_sys/XILA.md)
- [Upstream replacement work](https://github.com/xila-project/core/issues/803)
