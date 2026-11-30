# 0206. Reject lifecycle functions in the first loader

- Status: Superseded by 0221
- Date: 2026-11-19
- Source: Recorded ([Core #725](https://github.com/xila-project/core/pull/725))
- Crates: xila-native-loader, xila-abi-application
- Review trigger: A required C++ program uses static constructors.

## Context

The first loader had no contract for static constructors and destructors.
Accepting their metadata would let an application start without required
initialization.

## Decision

The first loader rejects nonempty initialization and finalization arrays. It
also rejects legacy `DT_INIT` and `DT_FINI` functions. Applications initialize
explicitly in their entry point.

## Impact on the design priorities

- No RAM, flash or processor measurement existed at the 2026-11-19 decision.
  The superseding change measured its loader cost (Core #917; see
  [0221](0221-run-declared-lifecycle-arrays.md)).
- The first loader fails the load before it allocates any memory, so a
  constructor is never silently skipped (Core #725).
- The first SDK and loader require only one application entry convention.

## Alternatives that were rejected

Reject silently ignoring the arrays: a constructor must never be silently
skipped, so the load fails with a constructors error before any allocation
(Core #725). Defer executing them until the entry can declare which lifecycle
contract it implements: this became the note-declared array contract of
[0221](0221-run-declared-lifecycle-arrays.md) (Core #917, 2026-11-28).

## Consequences

The original format could not run C++ static constructors.
[0221](0221-run-declared-lifecycle-arrays.md) adds an explicit array contract
and retains the rejection of legacy functions.

## References

- [Initial constructor policy](https://github.com/xila-project/core/pull/725)
- [Replacement lifecycle contract](https://github.com/xila-project/core/pull/917)
