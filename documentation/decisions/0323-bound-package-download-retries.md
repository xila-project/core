# 0323. Bound package download retries on hosted runners

- Status: Accepted
- Date: 2026-11-21
- Source: Recorded ([Core #809](https://github.com/xila-project/core/pull/809))
- Crates: all
- Review trigger: Hosted package failures continue after retries or the package manager gains equivalent bounded retries.

## Context

A hosted runner can lose most of a validation job to a slow package mirror. In
Core CI run 44780603471 the RISC-V job fetched 95.4 MB in 23 min 48 s (66.8 kB
per second) from the Ubuntu mirror: a trickle, not a stall, so the package
manager's per-request timeouts alone would never fire. The same run spent 24:08
(RISC-V) and 28:36 (Arm) in the SDK build package step, and run 44744085566
timed out at 30:07 (Core #809, 2026-11-21).

## Decision

Download packages with read and attempt time limits before installation. On a failed attempt, try another configured mirror. Keep the package lists in mise.

## Impact on the design priorities

Target RAM, flash memory and processor time were not measured. The configured download attempts and step timeout bound runner delays. All package tasks use the same helper.

## Alternatives that were rejected

Let the install command download from one mirror without a separate attempt
limit. A slow mirror can consume the job's time budget. Rely on the package
manager's per-request timeouts only (`Acquire::Retries`, `Acquire::http::Timeout`):
they catch dead connections but not a trickle; they stay as extra options
alongside the wall-clock limit (Core #809). Wrap one time limit around the whole
package apply: it could stop the package manager halfway through an unpack, so
the download and the install are split (Core #809). Cache the package archives:
cache writes come only from the main branch under the CI principles, so every
pull request would still hit the mirror, and a third-party action would spend
cache budget (Core #809). Pin a faster mirror: no controlled mirror exists, and
most runs already use the fast in-region mirror (Core #809). Write the helper as
a mise shell task: the Python standard library reads the task status, rotates
mirrors and keeps the per-job marker more readably, and it can be unit tested
(Core #809).

## Consequences

A successful retry reuses downloaded archives. The hosted retry policy leaves local package setup through mise.

## References

- [Bounded downloads and retries](https://github.com/xila-project/core/pull/809)
- [Trickle problem report](https://github.com/xila-project/core/issues/792)
- [Timeout problem report](https://github.com/xila-project/core/issues/787)
- [CI principles](https://github.com/xila-project/core/issues/480)
- [CI run 44780603471](https://github.com/xila-project/core/actions/runs/44780603471)
- [CI run 44744085566](https://github.com/xila-project/core/actions/runs/44744085566)
- [Hosted download limits](../../tools/ci/README.md)
- [Package setup helper](../../tools/ci/install_packages.py)
