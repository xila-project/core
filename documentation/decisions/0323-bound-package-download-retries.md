# 0323. Bound package download retries on hosted runners

- Status: Accepted
- Date: 2026-11-21
- Source: Recorded ([Core #809](https://github.com/xila-project/core/pull/809))
- Crates: all
- Review trigger: Hosted package failures continue after retries or the package manager gains equivalent bounded retries.

## Context

A hosted runner can lose most of a validation job to a slow package mirror. One run transferred 95 MB at 67 kB per second and took 24 minutes.

## Decision

Download packages with read and attempt time limits before installation. On a failed attempt, try another configured mirror. Keep the package lists in mise.

## Impact on the design priorities

Target RAM, flash memory and processor time were not measured. The configured download attempts and step timeout bound runner delays. All package tasks use the same helper.

## Alternatives that were rejected

Let the install command download from one mirror without a separate attempt limit. A slow mirror can consume the job's time budget.

## Consequences

A successful retry reuses downloaded archives. The hosted retry policy leaves local package setup through mise.

## References

- [Hosted download limits](../../tools/ci/README.md)
- [Package setup helper](../../tools/ci/install_packages.py)
