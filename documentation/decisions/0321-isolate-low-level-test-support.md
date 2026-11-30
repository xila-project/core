# 0321. Separate test support from the full runtime

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded ([Core #732](https://github.com/xila-project/core/pull/732))
- Crates: `xila-testing`, `xila-testing-support`
- Review trigger: A portable test suite needs a service that only the full environment supplies.

## Context

Cargo can unify features across a workspace test build. The `environment`
feature of `xila-testing` depends on the legacy ABI definitions; when any
workspace member enabled it, the feature unified across the test build and the
ABI definitions' own test binary linked the library twice (Core #732, merged
2026-11-19, fixes Core #711).

## Decision

Put low-level helpers in `testing_support`. Keep runtime fixture setup in `testing`. Use `testing_support` for reusable file system and memory conformance tests.

## Impact on the design priorities

Target RAM, flash memory and processor time were not measured. In the host
workspace test build with the graphics feature enabled (Rust 1.97.0), linking
reproduced 118 duplicate-symbol errors before the split and links after (Core
#732). All 447 focused tests passed after the conformance suite move (Core
#932, 2026-11-28). Conformance suites stay out of production library
interfaces.

## Alternatives that were rejected

Keep all helpers in the full environment or expose the conformance suites in production libraries. These choices pull runtime dependencies into low-level tests or expose test-only interfaces.

## Consequences

Low-level crates depend on the small support crate. Host helpers are gated by target. The portable memory suite also builds for WebAssembly.

## References

- [Support split](https://github.com/xila-project/core/pull/732)
- [Duplicate-symbol problem](https://github.com/xila-project/core/issues/711)
- [Test support](../../libraries/testing/support)
- [Conformance suite move](https://github.com/xila-project/core/pull/932)
