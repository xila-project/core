# 0306. Separate primary and extended checks

- Status: Accepted
- Date: 2026-10-23
- Source: Recorded ([Core #510](https://github.com/xila-project/core/pull/510))
- Crates: all
- Review trigger: An extended check becomes necessary to catch a regression before merge.

## Context

Routine validation, extended checks and publication use different triggers and
run times. The goals are a short pull request gate, few runner minutes and a
stable required branch-protection status (Core #480; split in Core #510, merged
2026-10-23).

## Decision

Run routine checks in the primary workflow and collect their results in the required status. Run extended checks on a schedule or by manual request.

## Impact on the design priorities

RAM, flash memory and runtime processor time were not measured. Routine changes
receive a common branch protection result. Separate workflows let maintainers run
extended checks independently. Validation: all 40 tasks validated, actionlint on
all workflows, formatting and extractor tests pass (Core #510).

## Alternatives that were rejected

Run extended checks and publication in every primary run. That would bind checks with different triggers to the same run.

## Consequences

A successful primary run gives the result of the primary checks. Extended results come from their own run.

## References

- [Workflow split](https://github.com/xila-project/core/pull/510)
- [CI principles](https://github.com/xila-project/core/issues/480)
- [Primary workflow](../../.github/workflows/ci.yml)
- [Extended workflow](../../.github/workflows/extended.yml)
