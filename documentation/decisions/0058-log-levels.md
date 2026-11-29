# 0058. Use explicit log levels and an ordered filter

- Status: Accepted
- Date: 2026-11-23
- Source: Recorded ([Pull request 841](https://github.com/xila-project/core/pull/841))
- Crates: `log`
- Review trigger: A supported output cannot represent its filter with one ordered threshold.

## Context

Different clients need the same names and comparisons for filtering log messages. [Pull request 841](https://github.com/xila-project/core/pull/841) (2026-11-23) is step 1 of the plan in [issue 840](https://github.com/xila-project/core/issues/840): spell out the level names, derive ordering by verbosity, and add the ordered filter.

## Decision

Expose full level names and an ordered `LevelFilter` with an `Off` state. Keep common string parsing and formatting in `log`.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

A filter encoded as an ordinary level cannot represent a disabled output. Independent level parsers can disagree.

## Consequences

Outputs can compare a record with the same filter semantics. The log ring and routing plan is a separate decision.

## References

- [Issue 840](https://github.com/xila-project/core/issues/840)
- [`subsystems/log/src/lib.rs`](../../subsystems/log/src/lib.rs)
