# 0426. Validate pull requests in a merge queue

- Status: Proposed
- Date: 2026-12-25
- Source: Recorded ([Core #1158](https://github.com/xila-project/core/issues/1158), [Core #480](https://github.com/xila-project/core/issues/480))
- Crates: none
- Review trigger: the queue removes more than one pull request in ten, GitHub can build one merge group for several pull requests, or the organization gets more than 20 runners.

## Context

The organization can run 20 jobs at the same time. On 25 December 2026, 335 jobs waited. Core #1158 refused a merge queue on 8 December 2026, because a second full run delays each merge. That decision kept the full run on each pull request and on `main`.

The last 15 successful runs of `ci.yml` for each event, before 25 December 2026, 11:00 UTC (medians):

| Event | Jobs | Runner minutes | Longest job | Time to the end, with the wait |
| --- | --- | --- | --- | --- |
| `pull_request` | 18 | 60.7 | `Host`, 13.9 minutes | 71.4 minutes |
| `push` to `main` | 18 | 63.5 | `Host`, 14.0 minutes | 31.6 minutes |

A pull request also starts 5 CodeQL jobs and at most 1 fuzz job. A push to `main` also starts 5 CodeQL jobs, 1 inventory job and 2 Pages jobs. The last 30 merged pull requests had 2.33 runs of `ci.yml` each (mean).

In the last 100 failed runs of pull requests, `Quality`, `Host`, `Bare metal` or `Host coverage` failed in 89. In the other 11, only jobs failed that this decision moves to the queue. In the same period, 629 runs passed, so about 1.5 percent of the runs would fail for the first time in the queue.

## Decision

- A pull request runs `Quality`, `Host`, `Bare metal` and `Host coverage`, and the fuzz job when its paths match.
- The merge queue runs all 17 required jobs on the commit that becomes `main`.
- A push to `main` runs only `Host coverage`, for the baseline of Codecov, and Pages.
- `Bare metal` stays on the pull request, because the size probe reads the description of the pull request when the baseline changes.
- A required job that only the queue runs has the condition `if: github.event_name != 'pull_request'`. It has no other condition, no `needs:` and no matrix. A policy test compares each job with this rule.
- The two ABI jobs and the six SDK jobs are separate jobs with shared steps (YAML anchors), because GitHub reports a skipped matrix job under its name without the matrix values. The names of the checks do not change.
- `main-validation.yml` starts `ci.yml` on `main` each night. This run saves the build caches. It also starts `ci.yml` after a push to `main` when the queue did not test the commit.
- On a pull request, `Quality` fails when the branch rule of `main` has no merge queue, or when GitHub does not give the rule after two requests.

### Why a skipped job is safe here

GitHub counts `success`, `skipped` and `neutral` as passed ([required status checks](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks)). The danger is a job that is skipped because another job failed. Here the condition reads only the event. On a pull request it is always false, and the skipped check only lets the pull request enter the queue. In the queue it is always true.

The queue tests a different commit than the pull request, so it does not use the skipped checks of the pull request:

- a failed or cancelled job is not in the list of passed results, so the queue removes the pull request;
- a missing job gives no result, and after the time limit the queue counts it as failed.

## Consequences

Jobs for 10 pull requests, calculated from the medians above, with all workflows:

| Case | One run for each pull request | 2.33 runs for each pull request |
| --- | --- | --- |
| Before | 500 | 820 |
| Queue, merges of 5 | 290 | 423 |
| Queue, merges of 10 | 280 | 413 |
| Queue, merges of 5, one failure, 3 builds at the same time | 351 | 484 |
| Queue, merges of 10, one failure, 10 builds at the same time | 460 | 593 |

- **The queue does not build a group one time.** It builds one merge group for each pull request, with the pull requests before it. The merge limits do not combine these builds ([merge queue](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue)). A group of 5 needs 5 full runs, not 1. The gain comes from the split and from the end of the second run on `main`.
- A failure also repeats the runs of the pull requests behind it that are in progress. A limit of 3 builds keeps this at 2 runs.
- A merge waits for one more run: at least 14 minutes, and longer when runners are busy.
- A failure of a job that only the queue runs appears late. `gh workflow run ci.yml --ref <branch>` runs all jobs on a branch before the queue.
- The build caches of `main` can be one day old. The effect on the run times is not measured.
- A merge that bypasses the queue is on `main` before its full run ends.
- The branch rule must have the queue before this change is on `main`. Without the queue, the skipped jobs count as passed and nothing runs them. The step in `Quality` checks this only at the time of the run.
- The queue finds the two breaks of Core #1158, because it tests the pull requests together.

## Alternatives

- **Keep the present workflows and add a queue.** The queue adds 17 jobs to each merge.
- **The same split without a queue.** `main` runs the full set after each merge: 360 jobs for 10 pull requests with one run each. A break is on `main` before a job finds it.
- **Two workflows, or one required job that collects the results.** A check that only the queue reports would block each pull request before the queue. A collecting job needs one more runner and was removed for its wait ([0306](0306-separate-primary-and-extended-checks.md)).
- **A job with an empty body on the pull request.** It gives the same result as a skipped job, but it uses a runner.
- **Cancel the older merge groups and require only the newest one (`HEADGREEN`).** This could give one run for a group. The documentation does not say what the queue does with an entry whose run was cancelled. It needs a test in another repository first.

## References

- [Primary workflow](../../.github/workflows/ci.yml)
- [Coverage workflow](../../.github/workflows/coverage.yml)
- [Policy tests](../../tools/ci/test_workflows.py)
