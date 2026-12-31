# 0456. Save persistent data completely or not at all

- Status: Accepted
- Partly supersedes: 0049, 0340, 0346, 0348, 0408 and 0445. The status of each of them names the part.
- Date: 2026-12-26
- Source: Recorded ([Core #1600](https://github.com/xila-project/core/issues/1600))
- Crates: `littlefs2-sys`, `xila-little-fs`, `xila-file-system`, `xila-virtual-file-system`, `xila-authentication`, `xila-users`
- Review trigger: LittleFS gets an upstream call that replaces a file in one commit; a record needs more than 4,096 bytes; a second persistent file system gets records.

## Context

A power cut, a full volume or an error of the device between two steps of a write left a state that no code expected. Each module repaired it in its own way.

- One file. LittleFS committed a new entry without the Xila attributes, and committed the attributes with the contents at the close. A directory needed one commit for the entry and one for the attributes. Eleven places wrote a new file and renamed it, each with its own rules for the stale file, the permissions and the errors.
- A group of files. An account is a user record, a group record, a grant and a home. A stop between two of them left a state that the load at start had to repair.

## Decision

1. **One commit for one file.** The local LittleFS function `lfs_file_save` writes the contents to new blocks through a handle without a directory entry. One metadata commit then stores the name, the structure and the attributes, for a new and for an existing file. A power cut leaves the previous entry or the complete new one. A new entry gets its inode before that commit ([record 0439](0439-give-each-little-fs-entry-a-persistent-inode.md)): the first new entry of a mount, and then each 64th one, adds one commit that reserves inodes. A power cut after it loses only unused numbers.
2. **Attributes at creation.** A new file is an exclusive save. The local `lfs_mkdir_attributes` stores the custom attributes in the commit that adds a directory to its parent. No entry without attributes can appear. `lfs_file_opencfg` does not change: no caller creates a file with it.
3. **Limit.** One save holds at most 4,096 bytes (`MAXIMUM_SAVE_SIZE`). The contents come from one buffer of the caller.
4. **Open handles.** A save returns `ResourceBusy` while a handle with write access is open on the file. A handle with read access keeps the previous contents until it closes.
5. **Result.** `Ok` means that the volume holds the new state. An error that comes before the function changes metadata means the previous state, and the mount continues: for example `AlreadyExists`, `ResourceBusy`, a `NoSpace` of the data blocks, and a failed read of the lookup. The LittleFS functions report with the output `committing` that a metadata change started. An error after that point does not tell if the commit reached the volume, and the state of LittleFS in RAM can then differ from the volume. The driver thus mounts the volume a second time and reads the entry through that mount: the answer is `Ok` for the new state, the first error for the previous state, and `InvalidState` when the mount or the read fails. A replacement never changes the kind of an entry.
6. **After an error during the commit.** The driver replaces its mount before the next operation, also when the answer was `Ok`. This applies to an error of the device in each commit, also in the close of a file, in a change of attributes and in the reservation of inodes: without a new mount, a later save could return `Ok` and be lost. It also applies to a `NoSpace` that comes after a first part of the change, for example when a directory moved and its parent has no space for the new address, and to a superblock pair that does not store data any more. Another `NoSpace` of a flush, a close, a change of attributes or a removal leaves the mount and the open files as they are, because the metadata did not change. A save, the creation of a file or a directory and a rename are different: the driver replaces its mount after each `NoSpace` of their metadata step, because it cannot see if the step started. The replacement does not wait for the open files and directories ([Core #1629](https://github.com/xila-project/core/issues/1629)): a service that never closes its root directory would block the volume until a restart. The open handles go to the new mount, without their place in a directory:
   - A file without write access continues to read the contents that it had. The scan for free blocks keeps its blocks until it closes. A file that was removed while it was open keeps its blocks in the same way ([Core #1634](https://github.com/xila-project/core/issues/1634)).
   - A file with write access returns `InputOutput` for each read, write, position change and flush, and for a read or a change of its attributes. The same is true after a failed write or a failed flush. Its close returns `InputOutput` when the file had data that the volume did not get, also after a second replacement. It never returns `Ok` for lost data.
   - A directory returns `InputOutput` for each read, rewind and position operation. Its close works, and a read of its attributes too, because that read uses the path. The program opens it again by its path, with a new permission check. A WebAssembly guest sees this when it reads its open root directory: the read returns `InputOutput`, and the guest must open the directory again. The paths below a guest root or below the home of a native program continue to work, because the virtual file system resolves each path from its text and does not use the open directory.
7. **Interface.** `FileSystemOperations::save_file` is the operation of a file system, and `File::save` is the function for programs. A file system that cannot save in one step returns `Unsupported` and changes nothing, for example the file system in memory. Neither function writes the file in several steps instead, because the caller could not see that it lost the guarantee. The rules of `File::save`:
   - The rights are those of an open with create and truncate.
   - A new file gets the user and the primary group of the task. A replacement keeps the owner, the group and the creation time.
   - Only the owner or root changes the mode. Only root can store the set-user and set-group bits, and a save by another user clears them.
   - A final symbolic link, a directory and a device are refused.
   - An entry without attributes, from an older volume, counts as a missing file, as in an open.
   - The checks and the save share the namespace lock.
8. **Groups.** A group of files has one record file. Its save or its removal is the only commit point. One function derives each other part from the record and can run again.
9. **Accounts.** One record for each account, `/system/accounts/users/<identifier>.json`, holds the private group and the `sudo` grant. A shared group keeps its members in its own record.
   - The private group has the name and the identifier of the account, so the record does not repeat them. The start registers the account, its private group and its grant together. The `sudo` group has no record: the users manager always has it.
   - The home is the only part outside the record. A creation saves the record and then creates the home. After a cut between them, the first session creates the home.
   - A new account whose home exists gets the identifier of the owner of this home, if that identifier is free. It is the case after a reset of the accounts. No other account and no group gets the identifier of an account record or of an owner in `/users`.
   - The first step of a removal saves the record without a login and without a grant, with a state that also says if the home stays. The identifier stays reserved until the record is removed. A second call, or the next change of an account or a group, finishes the removal.
   - `create_first_user` itself applies the rule of [0445](0445-open-the-first-installation-from-the-stored-records.md): a correct marker, or no trace of an account. Without them it returns `EarlierAccountFound`. The marker thus permits the first account also when homes exist. An image and a reset of the accounts write it. The creation of the first account removes it, and the start removes it when an account exists, for example after a power cut.
   - After an `InvalidState` (point 5), the accounts in memory can differ from the records, and the rules of a change use the memory. Each later change of an account or a group thus returns `InvalidState` until the next start loads the records. The login of the other accounts and the two resets continue to work.
   - Before 0.1 there is no conversion of the records of an older volume. Keep the old records, refuse a new first account, and ask for a new storage image. An old `sudo` record alone does not count: the first start of an older version wrote it without an account.
10. **Before 0.1:** the LittleFS function, `File::save`, the authentication records and the account format with its writers. Packages keep their journal and the service marker. The other modules move later.

## Alternatives that were rejected

- A staged directory with a rename, under a save lock. A rename that empties a directory can use a null pointer in LittleFS ([Core #1576](https://github.com/xila-project/core/issues/1576)). The stage needs a lock above the file system, a repair at mount and 8 KiB of flash memory for its own metadata pair.
- A new file and a rename in each module (the state before). It needs two or three commits, leaves a stale file after a cut, and each copy had other rules.
- An open with truncate, a write and a close. The old contents stay until the close, which is one commit. But a new file needs two commits, the first without attributes, and a handle with write access that another task opened before can store the old contents again.
- A journal for each record. It doubles the writes and needs a replay at start.
- To wait for the close of each handle before the mount is replaced. A guest keeps its root directory open, and a native program its home, so the volume stayed blocked until a restart.
- To make each old handle fail, also the readers. It costs about 100 bytes less of flash memory, but a program that only reads its files loses them after an error of another program.
- To open each directory again by its path in the driver. The path can name another directory after a rename, and the handle would list it without a new permission check. It also costs 264 bytes more on a Cortex-M4.
- A handle that fails after a save of its file, in place of `ResourceBusy`. The writer loses data without a signal at its write, and each handle needs a new state.
- A conversion of the accounts of an older volume at the start. It costs 2,552 bytes of flash memory in each image, and it needs rules for a full volume and for each half state of the old records.

## Impact on the design priorities

- Flash memory and RAM, size probe `default` on `thumbv7em-none-eabihf`, 2026-12-27: 1,088 bytes of flash memory for the save, 176 bytes for the creation of a directory, and no static RAM. The save needs one cache buffer (`cache_size` bytes) on the heap for the time of the call. It needs no static data.
- `File::save`, same probe, 2026-12-31: 360 bytes of flash memory in each image with the file system, and 1,072 bytes more in an image that calls it. No static RAM.
- The account records, same probe, 2026-12-31. An image that loads, creates, renames and logs in accounts and creates groups needs 15,104 bytes less of flash memory. About 2,700 of these bytes are the rename and the write with an offset of the virtual file system: another program in the image links them again. With the management of the accounts and the recovery, the image needs 13,432 bytes less. No change of the static RAM.
- Wear: one commit for contents that LittleFS stores in the directory block (at most the cache size and one eighth of a block), in place of two or three. Larger contents write their blocks and one commit.
- CPU time: one lookup, one write and one commit. After an error during the commit: one mount and one read of the entry for the check, then a second mount before the next operation. Each mount reads all metadata pairs of the volume.
- Security: a record with a secret has its owner and its mode in the commit that makes it visible.
- Maintainability: local patches in the vendored LittleFS. They are described in `libraries/littlefs2_sys/XILA.md`.

## Consequences

- `File::create` and `Directory::create` of `xila-little-fs` do not remove a half-created entry after an error, because that state cannot occur. The code that repairs entries without attributes from older volumes stays until a later pull request.
- A caller cannot save a file while another task has it open for writing.
- A file larger than 4,096 bytes still needs its own method, for example the journal of the package manager.
- An update of LittleFS must carry the local patches. The power cut tests of `xila-little-fs` find a patch that was lost.
- An error during the commit costs two mounts: one for the check, with one read of the entry, and one that replaces the mount of the driver before the next operation. Each mount reads all metadata pairs of the volume, and needs two caches and one lookahead buffer on the heap: 768 bytes with a cache of 256 bytes, 1,536 bytes with a cache of 512 bytes. The comparison of a file adds one cache.
- A mount reads all metadata pairs, so it fails when both blocks of one directory are damaged. Without an error during a commit, the present mount continues to read and change the other directories. After such an error, each operation returns the error of the new mount, also a read of an intact file, and a restart does not help. No data changes, but a program cannot copy the intact files. A commit that moves a directory can find the damage without an error of the device. The removal of an intact directory can also find it, after the entry is gone. Each change by a path then returns `CorruptData`, but the reads and the open files continue. After a rename that returns this error, the reads stop too.
- A full volume can refuse each change ([Core #1657](https://github.com/xila-project/core/issues/1657)). This needs at most one free block, a removed directory that holds a part of the global state, and a directory before it in the list that has no space for this part. The removal returns `NoSpace`. Each later removal of a file does the same, also after a restart, because each change first repairs the list. The reads continue. Before, the removal succeeded, but another file was lost.
- A save looks for its free blocks in one call. On a large volume with many small files, that scan can take long ([Core #1597](https://github.com/xila-project/core/issues/1597)). The stepped scan of the file write does not apply, because it needs an open file.
