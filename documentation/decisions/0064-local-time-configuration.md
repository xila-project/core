# 0064. Keep time zone policy separate from UTC clocks

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded ([Pull request 888](https://github.com/xila-project/core/pull/888))
- Crates: `local_time`, `time`, `task`
- Review trigger: A system needs several concurrent time zone policies.

## Context

Local time depends on a user-selected rule. UTC and elapsed time do not depend on that rule.

## Decision

Keep the persisted rule and local conversion in `local_time`. Publish the rule as `TZ` for programs. Preserve the clock manager's UTC interface.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Embedding local offsets in stored timestamps would change their meaning when the configuration changes.

## Consequences

Programs can inherit the rule. Changing it does not alter the UTC clock or stored file times.

## References

- [`subsystems/local_time/README.md`](../../subsystems/local_time/README.md)
- [Issue 463](https://github.com/xila-project/core/issues/463)
- [0029. Separate monotonic time from adjustable UTC](0029-clock-domains.md)
