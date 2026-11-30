# 0324. Convert civil time with compact time zone rules

- Status: Accepted
- Date: 2026-11-25
- Source: Recorded ([Core #879](https://github.com/xila-project/core/pull/879))
- Crates: `xila-time-zone`
- Review trigger: A caller needs historical conversions or a supported zone cannot use a recurring rule.

## Context

Civil time needs offset and daylight saving rules outside the mandatory clock. Xila targets devices with 256 KB of RAM.

## Decision

Parse Portable Operating System Interface time zone strings into an owned `TimeZone` value. Offer optional regional name tables from the Internet Assigned Numbers Authority. Report repeated local times with both candidate instants and skipped local times without an instant.

## Impact on the design priorities

A zone value uses 32 bytes and conversion allocates no heap. The deepest measured
frame was 128 bytes and the parse path 64 bytes (`-Z emit-stack-sizes`,
nightly). Probe setup: parse `CET-1CEST,M3.5.0,M10.5.0/3`, convert one instant in
both directions and walk every enabled table; linked for
thumbv7em-none-eabihf, Rust 1.97.0, `opt-level = "z"`, LTO, one code generation
unit, `panic = "abort"`. Result: 6,908 bytes linked with no table, 18,560 bytes
with all regional tables (451 names, table cost 11,652 bytes), 8,496 bytes with
the European table, 8 bytes of BSS (Core #879, merged 2026-11-25; time zone
library README). A wider probe in Core #879 (one string, one instant, whole
table) linked 7,094 bytes without tables and 22,232 bytes with all tables, and
7,327 to 23,153 bytes as a WebAssembly module. Processor time was not measured.
Explicit ambiguity lets callers choose a policy.

## Alternatives that were rejected

Use the closed Jiff prototype (Core #538): its Cortex-M probe linked 18,300 bytes
with Paris alone and 29,088 bytes with six zone identifiers (20,686 and 31,633
bytes as a WebAssembly module), against about 6.9 KiB of conversion code for the
POSIX design. Filtered chrono tables were also rejected: their recurring
transitions stop at 2100 (July 2200 in Paris returned +01:00 while Jiff returned
+02:00); Jiff was correct but too large (Core #538).

## Consequences

The optional tables reuse current rules and omit transition history. Some zones use approximations. Callers that need historical accuracy must account for these limits.

## References

- [POSIX time zone rules](https://github.com/xila-project/core/pull/879)
- [Proposal](https://github.com/xila-project/core/issues/466)
- [Time zone rules and size measurements](../../libraries/time_zone/README.md)
- [Rejected Jiff prototype](https://github.com/xila-project/core/pull/538)
