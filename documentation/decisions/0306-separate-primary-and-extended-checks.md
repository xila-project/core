# 0306. Separate primary and extended checks

- Status: Accepted. [0426](0426-validate-pull-requests-in-a-merge-queue.md) changes when the primary checks run.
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

Run routine checks in the primary workflow. The branch rule "Protect main" requires each of its jobs, except host coverage. Run extended checks on a schedule or by manual request.

Until 2026-12-23, one more job, `required`, collected the results, and the branch rule required only that job. It ran for 4 seconds, but it entered the queue after all other jobs and waited 24 minutes (median of the runs measured on 2026-12-23). The cost of the removal is that the rule names each job: a change of a job name, or of a matrix value, needs a change of the rule. A policy test compares the job names of `ci.yml` with the list of the rule.

Run host coverage in a parallel primary job on pull requests and pushes to
`main` ([Core #1036](https://github.com/xila-project/core/issues/1036)).
Use the same coverage task and object cache as the extended job. Reports from
`main` supply the project coverage baseline. The host job keeps its existing
feature-specific tests. Codecov reports coverage thresholds separately from the
required workflow status.

## Impact on the design priorities

RAM, flash memory and runtime processor time were not measured. Routine changes
do not wait for an aggregate job. Separate workflows let maintainers run
extended checks independently. Validation: all 40 tasks validated, actionlint on
all workflows, formatting and extractor tests pass (Core #510).

## Alternatives that were rejected

Run extended checks and publication in every primary run. That would bind checks with different triggers to the same run.

## Consequences

The required checks of a pull request give the result of the primary checks. Extended results come from their own run.

## References

- [Workflow split](https://github.com/xila-project/core/pull/510)
- [CI principles](https://github.com/xila-project/core/issues/480)
- [Primary workflow](../../.github/workflows/ci.yml)
- [Extended workflow](../../.github/workflows/extended.yml)
