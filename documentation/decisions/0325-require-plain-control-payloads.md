# 0325. Require plain data for control payloads

- Status: Accepted
- Date: 2026-11-25
- Source: Recorded ([Core #881](https://github.com/xila-project/core/pull/881))
- Crates: `xila-shared`
- Review trigger: A control command needs a payload that plain data cannot represent.

## Context

Size and alignment checks do not prove that caller-provided bytes form a valid Rust value. Some types reject specific bit patterns, and structure padding can expose uninitialized bytes.

## Decision

Require `PlainData` on typed control payloads. Use `plain_data!` to check field types, representation, size and alignment at build time. Require an exact size and alignment match before a cast.

## Impact on the design priorities

RAM, flash memory and processor time were not measured. Payload validation excludes invalid Rust values and padding. The trait needs no new dependency.

## Alternatives that were rejected

Allow arbitrary Rust types if size and alignment match. This leaves validity and padding unchecked.

## Consequences

Control structures must use fields with valid values for every bit pattern and no padding. Callers using raw bytes still need command-specific validation.

## References

- [Plain data contract](../../libraries/shared/src/plain_data.rs)
- [Structure alignment check](https://github.com/xila-project/core/pull/886)
