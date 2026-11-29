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

A zone value uses 32 bytes and conversion allocates no heap. The Cortex-M conversion probe linked 6,908 bytes without tables and 18,560 bytes with all regional tables. The deepest measured frame was 128 bytes. Processor time was not measured. Explicit ambiguity lets callers choose a policy.

## Alternatives that were rejected

Use the closed Jiff prototype. Its Cortex-M probe linked 18,300 bytes with Paris alone and 29,088 bytes with six zone identifiers.

## Consequences

The optional tables reuse current rules and omit transition history. Some zones use approximations. Callers that need historical accuracy must account for these limits.

## References

- [Time zone rules and size measurements](../../libraries/time_zone/README.md)
- [Rejected Jiff prototype](https://github.com/xila-project/core/pull/538)
