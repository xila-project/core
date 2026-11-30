# 0033. Keep reusable simulated devices in Core drivers

- Status: Accepted
- Date: 2026-11-03
- Source: Recorded ([Pull request 569](https://github.com/xila-project/core/pull/569))
- Crates: `drivers_core`, `network`
- Review trigger: A simulation needs runtime behavior that a deterministic driver cannot reproduce.

## Context

A simulated device can exercise the same contract in tests and in an assembled runtime. A test-only crate is the wrong owner for a reusable implementation: [pull request 569](https://github.com/xila-project/core/pull/569) (2026-11-03) records that Platforms also used the Wi-Fi mock at runtime in the native example demo mode, not only in tests, so the mock moved from `xila-testing` to `drivers/core`, which already held `NullDevice`.

## Decision

Keep portable device simulations in `drivers/core`. Let platform wiring and test fixtures choose the simulations they need.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Leaving an implementation in test support would force runtime users to depend on a test crate.

## Consequences

A test can drive the same network interface code as an assembled system. Device tests can control a simulated backend without platform hardware.

## References

- [Pull request 567](https://github.com/xila-project/core/pull/567)
- [Pull request 901](https://github.com/xila-project/core/pull/901)
- [`drivers/README.md`](../../drivers/README.md)
