# 0080. Give the portable hash device one owner in Core

- Status: Accepted
- Date: 2026-11-29
- Source: Recorded ([Pull request 943](https://github.com/xila-project/core/pull/943))
- Crates: `drivers_core`, `device`
- Review trigger: A target cannot use the portable device without exceeding its flash budget.

## Context

Several runtimes need the same software hashing device. Duplicated implementations can disagree on the command contract.

## Decision

Place the portable hash device in `drivers_core`. Enable it through the `hash` feature. Keep hash state per open handle.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Keeping copies in host and test code would maintain the same algorithms and control behavior in several places.

## Consequences

The approved reduction audit selects this owner. The move merged in [pull request 943](https://github.com/xila-project/core/pull/943) on 2026-11-29; [pull request 965](https://github.com/xila-project/core/pull/965) moved the test-support re-export with it. The device command contract stays in the device layer.

## References

- [0013. Expose hashing as a character device](0013-hashing-device.md)
- [Pull request 965](https://github.com/xila-project/core/pull/965)
- [`drivers/README.md`](../../drivers/README.md)
