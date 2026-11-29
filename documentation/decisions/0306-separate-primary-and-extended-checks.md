# 0306. Separate primary and extended checks

- Status: Accepted
- Date: 2026-10-23
- Source: Recorded ([Core #510](https://github.com/xila-project/core/pull/510))
- Crates: all
- Review trigger: An extended check becomes necessary to catch a regression before merge.

## Context

Routine validation, extended checks and publication use different triggers and run times.

## Decision

Run routine checks in the primary workflow and collect their results in the required status. Run extended checks on a schedule or by manual request.

## Impact on the design priorities

RAM, flash memory and runtime processor time were not measured. Routine changes receive a common branch protection result. Separate workflows let maintainers run extended checks independently.

## Alternatives that were rejected

Run extended checks and publication in every primary run. That would bind checks with different triggers to the same run.

## Consequences

A successful primary run gives the result of the primary checks. Extended results come from their own run.

## References

- [Primary workflow](../../.github/workflows/ci.yml)
- [Extended workflow](../../.github/workflows/extended.yml)
