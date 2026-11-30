# 0218. Confine native lookups to the open directory capability

- Status: Accepted
- Date: 2026-11-28
- Source: Recorded ([Core #908](https://github.com/xila-project/core/pull/908))
- Crates: xila-abi-application, xila-native-loader, xila-virtual-file-system
- Review trigger: A supported backend cannot preserve an open-directory grant across namespace changes.

## Context

Checking relative path syntax alone cannot constrain symbolic links or
concurrent renames. A path can change which directory it refers to after the
grant. The gap was found by the WebAssembly comparison in Core #835 and tracked
in Core #836 (2026-11-22): native directory capabilities followed symbolic links
across the whole namespace and did not pin against concurrent renames.

## Decision

Keep the granted directory open. Resolve native paths with the same beneath
resolver as the WebAssembly System Interface. Apply parent components after
resolving links. Pass the already-open executable to the loader.

## Impact on the design priorities

- Measured type layouts on Cortex-M4F with Rust 1.97.0: the ABI directory value
  is 12 bytes, or 24 bytes with its registry link (it was 20 and 32 bytes with
  one path buffer before). A registered directory capability on LittleFS
  retains 196 bytes of fixed state plus two path buffers in eight retained
  allocations (Core #908, 2026-11-28).
- Flash use and processor time are not measured.
- Reject escaping links, unverified mount crossings and lookups on backends that
  cannot enforce confinement. On path-based backends such as LittleFS, a rename
  or removal that would invalidate a pinned directory returns a busy status
  (Core #908).
- Native and WebAssembly paths reuse the same resolver.

## Alternatives that were rejected

Reject a lexical path check as the only guard: it cannot constrain symbolic
links or concurrent renames (Core #836). Reject reopening a verified executable
by name because the path can change between operations; the open executable is
passed to the loader instead (Core #908). Reject backends that cannot enforce
confinement: host file systems other than Linux fail closed (Core #836).

## Consequences

Directory-entry backends can follow a grant after a rename. Path-based backends
reject renames or removals that would invalidate a pinned directory. The
capability confines host calls made through it. Native code remains trusted.

## References

- [Directory capability gap](https://github.com/xila-project/core/issues/836)
- [WebAssembly comparison that found the gap](https://github.com/xila-project/core/issues/835)
- [Beneath resolver used by WebAssembly preopens](https://github.com/xila-project/core/pull/815)
- [Pinned directory resolution](https://github.com/xila-project/core/pull/908)
- [Follow-ups](https://github.com/xila-project/core/issues/909)
- [Lookup and rights contract](https://github.com/xila-project/core/blob/9192cac4/libraries/abi/application/README.md)
