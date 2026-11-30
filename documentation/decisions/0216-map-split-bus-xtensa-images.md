# 0216. Map Xtensa executable and data addresses separately

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded ([Core #894](https://github.com/xila-project/core/pull/894))
- Crates: xila-native-loader, xila-sys
- Review trigger: A new split-bus architecture needs native image loading.

## Context

Some Xtensa targets use different instruction and data addresses for the same
physical allocation. A single relocation base gives incorrect pointers on these
targets. On the ESP32-S3 the internal D/IRAM arena and its IRAM alias both map
the allocation (Platforms #242, 2026-11-26).

## Decision

Let `ExecutableMemory` expose the instruction address separately from the data
allocation address. For split-bus Xtensa, select the address from the target
segment's permissions. Keep executable contents and read-only data in separate
loadable segments.

## Impact on the design priorities

- The two addresses refer to one allocation. Image overhead, flash use and
  processor time are not measured.
- Verified under QEMU: the ESP32-S3 self-test passed at 0x403cb700 with a
  2,320,048-byte application in a 3,473,408-byte span (66.79 percent), and the
  ESP32-C6 self-test passed at 0x4086e610 with 854,128 bytes in 1,572,864 bytes
  (Platforms #242, 2026-11-26).
- Reject segments that are both writable and executable in split-bus mode.
- Keep the unified-address linker layout on targets that do not need split-bus
  support.

## Alternatives that were rejected

Reject a single relocation base on split-bus targets. Reject split-bus mappings
on architectures for which Core has no relocation contract.

## Consequences

The Xtensa SDK selects the split-bus linker script. A port must provide the
executable alias. Flash execution in place remains a separate decision.

## References

- [Split-bus relocation and Xtensa SDK](https://github.com/xila-project/core/pull/894)
- [Split-bus memory and board validation](https://github.com/xila-project/platforms/pull/242)
- [Split-bus board status](https://github.com/xila-project/platforms/issues/115)
- [Mapped address contract](https://github.com/xila-project/core/blob/9192cac4/libraries/native_loader/README.md)
