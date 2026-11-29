# 0001. Separate file operations from the host implementation

- Status: Accepted
- Date: 2023-11-20
- Source: Recorded ([Commit `ad4f293c`](https://github.com/xila-project/core/commit/ad4f293ca89310a5b83e0df34304165402ad5254), [Commit `0b5cd413`](https://github.com/xila-project/core/commit/0b5cd413668142095b886ac9e23e4b9b6c7a80d1), [Pull request 3](https://github.com/xila-project/core/pull/3))
- Crates: `file_system`
- Review trigger: A backend requires a host-only type in the file system contract.

## Context

The first file system implementation targeted Linux only (commit `357765aa`, 2023-11-05). On 2023-11-20 the maintainer reorganized the module and started an SD card driver (commit `ad4f293c`, "Reorganize everything and start to add SD driver"). The module then split the file operation contracts (`File_system/Generics`) from the drivers (`File_system/Drivers`): the native driver implements the contract for the host file system, and the SD driver implements it for a card (commit `0b5cd413`, 2023-11-22). A backend contract lets the same file operations serve another storage implementation.

## Decision

Define file system operations and path types separately from the host driver. Keep the implementation of host operations in the host backend.

## Impact on the design priorities

- RAM: not measured.
- Flash memory: not measured.
- CPU time: not measured.
- Security and stability: not measured.
- Maintainability: not measured.

## Alternatives that were rejected

Using host-specific file types throughout Core would make other storage implementations depend on the host interface.

## Consequences

The first backend used the host file system. The later virtual file system used this separation to select backends by mount.

## References

- [Commit `ad4f293c`](https://github.com/xila-project/core/commit/ad4f293ca89310a5b83e0df34304165402ad5254)
- [Commit `0b5cd413`](https://github.com/xila-project/core/commit/0b5cd413668142095b886ac9e23e4b9b6c7a80d1)
- [Commit `4b917e43`](https://github.com/xila-project/core/commit/4b917e438265ea879929419e8a6e307a79beac9e)
- [Commit `357765aa`](https://github.com/xila-project/core/commit/357765aad7532de60f63700711707f3936cc62fe)
- [Pull request 3](https://github.com/xila-project/core/pull/3)
- [`libraries/file_system/src/lib.rs`](../../libraries/file_system/src/lib.rs)
- [0006. Separate file paths from file system implementations](0006-virtual-file-system.md)
