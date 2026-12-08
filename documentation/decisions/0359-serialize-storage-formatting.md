# 0359. Serialize storage formatting with device and mount operations

- Status: Accepted
- Date: 2026-11-30
- Source: [Platforms issue 219](https://github.com/xila-project/platforms/issues/219)
- Crates: `xila-virtual-file-system`, `xila-little-fs`

This record was renumbered from 0338 to avoid a duplicate number.

## Context

Firmware knows the geometry of removable storage and the intended mount
point. A shell command must be able to format that storage while other
tasks can open devices or use the mount namespace.

## Decision

Firmware registers the device, its mount directory and a format function.
The VFS holds its namespace and block device write locks from validation
through the new mount. It detaches only an idle file system that uses
the registered device at that directory. It refuses the operation if the
same device backs the root or another mount.

The operation uses normal busy checks. It does not force an unmount.
Firmware must register only discrete devices with no overlapping storage
because pointer identity cannot detect overlaps between device wrappers.

The VFS keeps the existing mount reference until the file or directory object
is dropped. Closing in place closes its context and keeps the reference.
Formatting returns `ResourceBusy` while an object still holds a reference to
the target mount. It also refuses while any detached mount has a live reference
because a detached backend cannot identify its backing device. This uses the
existing reference count and adds no allocation or field per handle.

## Consequences

The format function runs synchronously while the two locks are held.
It must not enter the VFS. A failed format leaves the old file system
unmounted. The feature is optional. With it off, the format registry and
the backing-device check are absent.
