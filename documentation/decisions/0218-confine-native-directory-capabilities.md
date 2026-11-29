# 0218. Confine native lookups to the open directory capability

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Core #908](https://github.com/xila-project/core/pull/908))
- Crates: xila-abi-application, xila-native-loader, xila-virtual-file-system
- Review trigger: A supported backend cannot preserve an open-directory grant across namespace changes.

## Context

Checking relative path syntax alone cannot constrain symbolic links or
concurrent renames. A path can change which directory it refers to after the
grant.

## Decision

Keep the granted directory open. Resolve native paths with the same beneath
resolver as the WebAssembly System Interface. Apply parent components after
resolving links. Pass the already-open executable to the loader.

## Impact on the design priorities

- RAM use is not measured.
- Flash use is not measured.
- Processor time is not measured.
- Reject escaping links, unverified mount crossings and lookups on backends that
  cannot enforce confinement.
- Native and WebAssembly paths reuse the same resolver.

## Alternatives that were rejected

Reject a lexical path check as the only guard. Reject reopening a verified
executable by name because the path can change between operations.

## Consequences

Directory-entry backends can follow a grant after a rename. Path-based backends
reject renames or removals that would invalidate a pinned directory. The
capability confines host calls made through it. Native code remains trusted.

## References

- [Directory capability gap](https://github.com/xila-project/core/issues/836)
- [Pinned directory resolution](https://github.com/xila-project/core/pull/908)
- [Lookup and rights contract](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/README.md)
