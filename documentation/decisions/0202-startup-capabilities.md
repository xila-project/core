# 0202. Pass launch capabilities in a size-prefixed startup block

- Status: Accepted
- Date: 2026-11-12
- Source: Recorded ([Core #613](https://github.com/xila-project/core/pull/613))
- Crates: xila-abi-application
- Review trigger: A new startup grant cannot fit the size-prefixed structure contract.

## Context

A linked C entry needs its own arguments and standard streams. Process-wide
launch state would make concurrent invocations share those values.

## Decision

Pass one borrowed `XilaStartup` block at entry. Put its size first so an entry
can check whether a field exists. Represent absent grants with null pointers.
Keep the host responsible for borrowed launch resources.

## Impact on the design priorities

- RAM use is not measured.
- Flash use is not measured.
- Processor time is not measured.
- A launch supplies its own grants. This convention does not isolate native
  code.
- An entry can check the structure size before it reads an appended field.

## Alternatives that were rejected

Avoid growing the entry signature for each additional grant: the size-prefixed
structure is extensible, and an entry checks the size before it reads an
appended field. Core #831 appended `XilaStartup.network` as the last field, and
images built before that change keep starting because the entry refuses only a
startup block smaller than the one it was built with. Avoid global launch state
because concurrent invocations would share those values.

## Consequences

The same entry shape serves linked and loaded programs. The merged layout adds
the versioned `XilaSystemTable` table described in
[0204](0204-generate-the-application-abi.md).

## References

- [Startup convention](https://github.com/xila-project/core/pull/613)
- [Current startup layout](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/src/startup.rs)
