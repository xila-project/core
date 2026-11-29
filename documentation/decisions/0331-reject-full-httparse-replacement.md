# 0331. Reject the full httparse parser replacement

- Status: Rejected
- Date: 2026-11-29
- Source: Recorded ([Measured review](https://github.com/xila-project/platforms/pull/271#issuecomment-7247869953))
- Crates: `xila_http`
- Review trigger: Measurements show that the shared parser fits the RAM and flash budgets of the 32-bit targets.

## Context

The proposed parser replacement consolidated request parsing and response inspection. Core already used `httparse` for response framing.

## Decision

Keep the existing request parser and response inspection. Keep only the unused response builder removal in the replacement branch.

## Impact on the design priorities

The full change added about 0.5 KB of stack per request head and a heap copy. It added about 1.3 to 1.7 KB of flash memory on measured 32-bit targets. Processor time was not measured. Removing about 150 lines did not justify the memory cost.

## Alternatives that were rejected

Use `httparse` for request heads and response inspection. The per-request header array and extra copy increased memory use.

## Consequences

The merged Core code keeps the existing parser paths. The response builder removal is a separate change on the pull request branch.

## References

- [Core parser proposal](https://github.com/xila-project/core/pull/944)
- [Response builder removal](https://github.com/xila-project/core/commit/404c2643)
