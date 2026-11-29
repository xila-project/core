# 0078. Keep file system conformance tests in testing support

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Pull request 932](https://github.com/xila-project/core/pull/932))
- Crates: `file_system`, `testing_support`
- Review trigger: A backend cannot run the shared suite without creating a dependency cycle.

## Context

Several file systems need the same contract checks. The file system interface does not need to export test helpers to production consumers.

## Decision

Place the shared file system conformance suite and test macros in `testing_support`. Have each implementation run the shared suite.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Keeping a test feature in the file system contract would leave testing support in its public surface.

## Consequences

Implementations can test the same contract without expanding the production contract. All 447 focused tests passed after the move ([pull request 932](https://github.com/xila-project/core/pull/932), 2026-11-28). Test fixtures stay outside the runtime API.

## References

- [Pull request 965](https://github.com/xila-project/core/pull/965)
- [`libraries/file_system/src/lib.rs`](../../libraries/file_system/src/lib.rs)
- [Pull request 930](https://github.com/xila-project/core/pull/930)
