# 0362. Share the file open poll function

- Status: Accepted
- Date: 2026-12-08
- Source: Recorded ([Core #1163](https://github.com/xila-project/core/issues/1163))
- Crates: `xila-virtual-file-system`
- Review trigger: A compiler upgrade merges the duplicate poll functions, or the heap budget of a supported board changes.

## Context

The compiler emits several copies of the poll function for
`VirtualFileSystem::open_with_root`. Inlining also brings that function into
some copies of `VirtualFileSystem::open`. Both kinds of copies take space in the
linked firmware.

## Decision

Erase the type of the `open_with_root` future at its entry point. The entry
point allocates a pinned box for the future. Each caller polls the same
implementation through the future trait object. The public open methods
retain their asynchronous signatures.

## Impact on the design priorities

The measurements use the default board firmware on Platforms `d96637b`,
Core `8745b18e`, and Applications `c9fdd3c3`, with the `release-embedded`
profile. Flash is the sum of the allocated ELF sections stored in the image.
Static RAM is the sum of the `.data` and `.bss` sections.

| Board | Flash before (bytes) | Flash after (bytes) | Static RAM before and after (bytes) | Root poll functions before and after |
| --- | ---: | ---: | ---: | ---: |
| Classic WT32-SC01 | 2,962,963 | 2,924,675 | 135,204 | 4 to 1 |
| Arduino Nano 33 BLE | 378,556 | 375,428 | 2,140 | 1 to 1 |

- RAM: Each call holds a 472-byte heap block. Four concurrent calls hold
  1,888 bytes in these blocks.
- CPU time: Each call allocates and frees the block. Each poll uses one
  indirect call.
- Security and stability: The open operation keeps its permission checks,
  cooperative yields and namespace lock ordering.
- Maintainability: The entry point owns the allocation and the original
  open operation remains in one asynchronous function.

## Alternatives

Each result below is relative to the build that boxes `open_with_root` alone.

| Additional change | Classic flash change (bytes) | Nano flash change (bytes) | Additional heap block per call (bytes) |
| --- | ---: | ---: | ---: |
| Box `open` | -132 | +192 | 32 |
| Share the `open` poll method with a typed adapter | +604 |  | 0 |
| Box `hash_password` | -1,308 | +936 | 296 |
| Box `generate_salt` | -2,272 | +680 | 288 |

The typed adapter increased flash on the classic board, which ended that
experiment. The other changes increased both flash and heap use on the Nano.

## Consequences

The open methods that use `open_with_root` acquire the heap block when they
start the lookup. Completion or cancellation drops the future and releases
the block.

## References

- [Core #1163](https://github.com/xila-project/core/issues/1163)
- [Workspace #52](https://github.com/xila-project/workspace/issues/52)
- [0360. Yield to the executor during long file system operations](0360-yield-during-file-system-operations.md)
