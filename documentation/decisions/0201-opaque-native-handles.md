# 0201. Pass typed opaque handles in the native interface

- Status: Accepted
- Date: 2026-11-12
- Source: Recorded ([Core #609](https://github.com/xila-project/core/pull/609))
- Crates: xila-abi-application
- Review trigger: A measured workload needs handle validation that opaque pointers cannot provide.

## Context

Native file calls need the open object, its rights and its task identity. A
firmware-wide table would add a lookup to each call.

## Decision

Pass pointers to typed opaque objects. Use a directory capability, an open
directory with granted rights, for path access. A child capability can only
reduce rights. Read and write directly through the caller's buffer.

## Impact on the design priorities

- Read and write allocate no intermediate buffer.
- On x86_64 the `File` object is 104 bytes and the `Directory` object 40 bytes
  (Core #609, 2026-11-12).
- Calls avoid the table lookup. Flash use and per-call processor time are not
  measured.
- Callers must supply live pointers and serialize access to each object.
- The ABI keeps the object layout private.

## Alternatives that were rejected

Reject a global integer handle table at the ABI boundary. Each call would pay a
table lookup, take a context argument and read global state (Core #609). The
POSIX layer provides its own file descriptor table above that boundary on the
process heap (Core #758).

## Consequences

Core can change the object layout without changing the pointer representation.
Process cleanup uses the registry in
[0212](0212-own-native-resources-outside-call-frames.md). The confinement rules
are in [0218](0218-confine-native-directory-capabilities.md).

## References

- [Native C interface](https://github.com/xila-project/core/pull/609)
- [Application ABI contract](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/README.md)
