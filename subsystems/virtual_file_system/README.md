# Virtual file system

## Trust and task context

Native code is trusted kernel code. VFS permission checks provide a consistent
API and prevent accidental misuse of task context; they do not isolate native
components from each other. Untrusted code belongs in the WASM runtime, whose
host bindings must supply the guest's task context and enforce its capabilities.
Calling a backend directly from native code is a trusted kernel operation.

Files opened through the VFS retain the opening task's authority. Duplicates
retain the same authority, while subsequent user changes on that task are read
at each metadata mutation. Authority is bound to the manager and a non-reused
registration generation: task exit or numeric ID reuse invalidates it. Moving a
handle between native components retains that opening context; native callers
that need another task's context should open a handle for that task.

## Storage formatting

The optional `storage-format` feature, also available through the `xila`
crate, allows firmware to register a block device and its file system format
function. The mount directory must exist before formatting. Register only
devices with storage separate from the system volume and other devices.

Only root can format a registered device.
The caller obtains confirmation before invoking the operation. The VFS
refuses the root volume, an unrelated mount at the requested directory,
nested mounts, and live handles to the device or its mount. A handle closed
in place stays live until the caller drops it. The VFS also refuses to format
while a handle to a detached mount is live. It holds the namespace and block
device locks while it detaches the old file system, formats the device, and
mounts the new file system. A failed format leaves the old file system detached.

## Save a record

`File::save` creates or replaces a file of at most 4,096 bytes in one step. A
power cut leaves the previous file or the complete new one. Use it for each
record. Do not write a temporary file and rename it.

LittleFS gives this guarantee. A file system without the operation
(`FileSystemOperations::save_file`) returns `Unsupported` and changes nothing.
The file system in memory is one of them: it stores no file contents.

A record has the permissions of the call from its creation on. The save fails
with `ResourceBusy` while the file is open for writing. After `InvalidState`,
read the record again: the device failed, and the volume holds the previous or
the new record. After each other error, it holds the previous record. See
[decision record 0456](../../documentation/decisions/0456-save-persistent-data-completely-or-not-at-all.md).

## Mount identifier

`Statistics::mount` identifies the mount that has an entry, from 1 to 255. The
root has 1. An entry on no mount, such as an unnamed pipe, has 0. Two entries
are the same only when `mount` and `inode` are equal, because file systems can
use the same inode numbers. The value stays the same while the file system is
mounted. A later mount can get the value of a file system that was unmounted
and has no open handle. A mount fails with `NoSpace` if 255 identifiers are in
use.

LittleFS gives each new file and directory its own inode. A block device node
and a character device node can have the same inode, so equal values do not
prove that two entries are the same.

## Directory capabilities

A `DirectoryCapability` is the root of path lookups, for example the lookups of a native
program. There are two types:

- `VirtualFileSystem::pin_directory` opens a directory. A lookup cannot leave it with
  `..` or with an absolute symbolic link.
- `DirectoryCapability::namespace` is the root of the namespace. Its lookups are the
  lookups of an absolute path: they cross mounts, follow absolute links and keep `..`
  at the root. It holds no open directory. Only the permissions of the task limit it,
  so give it only to trusted code. It needs the optional `namespace_capability` feature.

A directory that such a capability opens is a pinned directory.

The host of native programs (`xila-abi-application`) enables `namespace_capability`.
Firmware without native programs does not contain this type of capability.

## Volume statistics

The optional `volume_statistics` feature, also available through the `xila`
crate, reports the size and the free space of a volume:

- `VirtualFileSystem::get_volume_statistics` takes a path and follows links.
- `VirtualFileSystem::get_volume_statistics_beneath` and
  `DirectoryCapability::get_volume_statistics` take a path that cannot leave a
  directory. A host uses them for its guests.
- `File::get_volume_statistics` takes an open file.

A task can read the values of each volume that it can reach. It must be able to
search each directory of the path, as for `get_statistics`. It needs no
permission on the entry itself. A guest reaches only the volumes beneath its
directory.

The free space is an estimate. Another task can write immediately after the
call, and the metadata of a new file takes space too. A program must still
handle `NoSpace` from a write.

| File system | Result |
| --- | --- |
| LittleFS | Block size, block count and free blocks |
| Memory file system, with the device nodes | `Unsupported`: it has no fixed size |
| Open device or pipe | `Unsupported` |
| Backend without `FileSystemOperations::get_volume_statistics` | `Unsupported` |

Xila keeps no copy of the values. LittleFS reads all its metadata for each call,
so call it on a user action and not in a loop. The call yields to the executor
before the file system starts to count, but not during the count. All tasks of
the device wait for the count. A host must thus limit the calls before it offers
them to a guest. The call does not check the volume: damaged metadata can give a
wrong value. See decision record 0418.

## Program that opens a device

The optional `device_opener` feature gives a character device the user and the
program that open it: the virtual file system calls
`file_system::CharacterDevice::open_for` instead of `open`. The name of a
verified package or of a service starts with `file_system::PACKAGE_NAME_PREFIX`.
Another program has the name of its file, which a user can choose. A device that
uses the program enables the feature. A device that does not implement `open_for`
does not change. See decision record 0447.

## Search for free blocks

LittleFS must read the block list of each file before it can use a new block. On
a volume with much data, this holds the executor for a long time. With the
optional `stepped_block_scan` feature, also available through the `xila` crate,
`File::write` does this work in short steps and yields between them. The file
system is not locked during a yield. A write that cannot yield does the work in
one call. See decision record 0451 for the operations that have no steps.

## Directory entry operations

Another program can change the directories of some file systems, such as a
directory of the host. A path can then name another directory after a permission
check. Such a backend implements `file_system::DirectoryEntryOperations`. The
virtual file system opens each directory of a path once, checks the open
directory, and names only the entry in it.

The optional `directory_entry_operations` feature of the `xila-file-system` crate
adds `FileSystemOperations::directory_entry_operations`, with which a backend
offers these operations. The crate of the backend enables it, as the host file
system of the desktop does. Without the feature, such a backend does not compile,
and the firmware contains no code for open parent directories.

LittleFS and the memory file system take paths. Only the virtual file system
changes them, and it holds the lock of the namespace from the check to the end of
the operation. A backend that has neither its own namespace nor these operations
must keep the default `supports_confined_namespace`: the virtual file system then
refuses each confined lookup on it. See decision record 0476.

## Metadata mutation

Path and descriptor mutations share the owner/root authorization policy.
Changing path ownership is root-only. Descriptor ownership changes currently
return `Unsupported` for root and are denied for non-root callers;
use the path API for supported ownership changes. Read/write access alone never
grants permission to change a foreign file's metadata.

Synchronous descriptor mutations attempt the existing namespace and task locks
once, returning `WouldBlock` on contention. They do not block an executor
waiting for those locks. Path metadata mutations use the namespace write guard
to serialize authorization and mutation with rename and descriptor mutations.
Lock order is namespace, then a short task credential lookup, then backend
filesystem and file context. Backend operations remain synchronous probes;
no polling I/O contract is changed.

LittleFS synchronizes configured metadata buffers across independent opens
under its filesystem lock. It matches native metadata-pair/entry identities,
not saved pathname prefixes; unlink/replacement must not update old objects.
A namespace metadata commit uses a short-lived native open to pin that identity
through metadata relocation. It adds a temporary native cache of the configured
LittleFS cache size, released before returning.

LittleFS descriptor metadata mutations have explicit limitations:

- Read-only opens return `Unsupported` rather than reporting a change
  that disappears on close.
- A native `DUSTY` open has stale file data after another independent open's
  commit. Its metadata mutation returns `ResourceBusy`; reopen the file.
- An `ERRED` open returns `InputOutput`. Metadata cache changes are published to
  other opens only after a successful commit.
- Renaming an open source file returns `ResourceBusy`; close it and retry.
  Native LittleFS otherwise detaches those source handles during rename.

Independent writer/append consistency and failing close/Drop semantics remain
separate work; these restrictions do not implement a complete POSIX interface.
WASI traversal confinement is also separate from metadata authorization.

## Cooperative yielding

Storage backends such as LittleFS and the memory file system finish operations
synchronously. To keep long loops of file, directory or path operations from
starving peer tasks or the hardware watchdog supervisor, asynchronous
operations in `VirtualFileSystem` charge work units to a shared 1-byte counter
before taking any lock or invoking a storage backend: 1 unit per namespace
operation, directory read or storage flush, and 1 unit per started 4,096 bytes
(clamped to 8) of a regular file or block device read or write. Whenever the
counter crosses a multiple of 8, the operation wakes its own task and returns
`Poll::Pending` once before acquiring any lock. Pipes and character devices are
not charged because they already suspend when empty or full. `File::write_to_path`
chunks writes at 32 KiB so large single-slice writes also yield. Its first
write, which follows the truncation, is not charged.

A yield is skipped and stays due when the waker has a null data pointer, which
is the waker of `task::block_on`, or while a `YieldSuppression` exists. The
first charged operation after that yields. The graphics lock holds a
`YieldSuppression`, because other tasks wait for that lock with
`task::block_on`.

A single `File::read` or `File::write` call still passes its entire slice to
the backend in one call, and a single synchronous backend call (such as a
LittleFS free-block scan or `format_block_device`) cannot yield from inside the
backend. See decision record 0360.

## Allocation observations

Same 256-byte-cache fixture on an x86_64 host, counting Rust `GlobalAlloc`
requests on the executing test thread:

| Workload | Before | After |
| --- | ---: | ---: |
| Synchronous file object size | 80 bytes | 104 bytes |
| Open an existing file | 11 requests | 11 requests |
| Descriptor chmod | 0 requests | 0 requests |
| Path chown with an open file | 4 requests | 4 requests |
| One read / one write | 0 / 0 requests | 0 / 0 requests |

These request counts exclude LittleFS's native allocator; the temporary probe
cache described above is additional. Task metadata adds one `u64` generation,
and each manager adds one `u64` counter, without registration heap allocations.
These observations are not MCU measurements, a peak-heap benchmark, or a latency
or binary-size comparison.

## Nodes of an earlier start

A device node or a named pipe node on a persistent file system stays after a
restart. It names its device or pipe by the inode. Each constructor takes the
node generation, the upper half of each new inode. The platform gives a number
that is different at each start, for example a pseudorandom number. An old node
then does not name a device or a pipe of this start. See record
[0414](../../documentation/decisions/0414-give-each-start-its-own-device-inodes.md).

## Design decisions

- [0004. Associate running tasks with user and group identities](../../documentation/decisions/0004-task-identity.md)
- [0005. Use borrowed paths for file system operations](../../documentation/decisions/0005-borrowed-paths.md)
- [0006. Separate file paths from file system implementations](../../documentation/decisions/0006-virtual-file-system.md)
- 0007. Keep subsystem managers in process-wide singletons (superseded by 0017; see the index)
- [0009. Keep task and user policy above file system backends](../../documentation/decisions/0009-file-system-policy.md)
- [0017. Pass runtime managers explicitly](../../documentation/decisions/0017-explicit-managers.md)
- [0019. Use one polling contract for device input and output](../../documentation/decisions/0019-polling-input-output.md)
- 0020. Authorize shared state through application identities (superseded by 0032; see the index)
- [0021. Separate executable payloads from mutable data](../../documentation/decisions/0021-runtime-hierarchy.md)
- [0022. Resolve symbolic links in the VFS namespace](../../documentation/decisions/0022-symbolic-links.md)
- [0023. Expose system shutdown as a device command](../../documentation/decisions/0023-shutdown-control-device.md)
- [0025. Bind descriptor metadata changes to the opening task](../../documentation/decisions/0025-descriptor-authority.md)
- [0026. Protect mount points from namespace changes](../../documentation/decisions/0026-mount-namespace.md)
- [0027. Select one permission class for each access check](../../documentation/decisions/0027-permission-classes.md)
- [0032. Use user and group permissions for application state](../../documentation/decisions/0032-posix-applications.md)
- [0036. Separate shutdown from hardware power control](../../documentation/decisions/0036-system-lifecycle.md)
- [0043. Allow shared writes with sticky directory protection](../../documentation/decisions/0043-shared-sticky-directories.md)
- [0044. Mount device nodes on a memory file system](../../documentation/decisions/0044-volatile-device-mount.md)
- [0048. Treat native code as trusted in Core](../../documentation/decisions/0048-native-trust.md)
- [0049. Store each account's home independently of its name](../../documentation/decisions/0049-recorded-home.md)
- [0053. Use one input and output error catalog](../../documentation/decisions/0053-unified-input-output-errors.md)
- [0055. Track open device references by mount identity](../../documentation/decisions/0055-device-mount-identity.md)
- [0056. Enforce directory confinement during path resolution](../../documentation/decisions/0056-directory-confinement.md)
- [0062. Pass final metadata to the backend when creating an entry](../../documentation/decisions/0062-creation-attributes.md)
- [0069. Use sorted vectors for small file system registries](../../documentation/decisions/0069-compact-file-system-registries.md)
- [0072. Use the shared error paths and standard conversions](../../documentation/decisions/0072-d3-canonical-error-types.md)
- [0079. Select shutdown mounts without a sort buffer](../../documentation/decisions/0079-deepest-mount-first.md)
- [0081. Keep synchronous VFS backend operations out of async state machines](../../documentation/decisions/0081-synchronous-backend-probes.md)
- [0203. Suspend blocking native calls on stackful coroutines](../../documentation/decisions/0203-suspend-blocking-native-calls.md)
- [0212. Keep native process resources outside suspended call frames](../../documentation/decisions/0212-own-native-resources-outside-call-frames.md)
- [0218. Confine native lookups to the open directory capability](../../documentation/decisions/0218-confine-native-directory-capabilities.md)
- [0360. Yield to the executor during long file system operations](../../documentation/decisions/0360-yield-during-file-system-operations.md)
- [0404. Free the entry of a removed device node](../../documentation/decisions/0404-free-the-entry-of-a-removed-device.md)
- [0418. Report the size and the free space of a volume](../../documentation/decisions/0418-report-the-size-and-free-space-of-a-volume.md)
- [0447. Give a device the program that opens it](../../documentation/decisions/0447-give-a-device-the-program-that-opens-it.md)
