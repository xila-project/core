This copy of `littlefs2-sys` is based on Xila's upstream fork at
`2c2aab090f7592d79eec991656c03797d1a22c8f`. It contains the source files
of LittleFS and their BSD license. The second variant of the fork,
`littlefs-patched/` with the Cargo feature `unstable-littlefs-patched`, had no
user and is removed. Its build
script defaults to Core's `libraries/little_fs/include/little_fs_config.h`,
while retaining the `LITTLEFS_CONFIG` override for downstream targets.

The `tinyrlibc` feature is removed. LittleFS calls `strcpy`, `strchr`,
`strspn` and `strcspn`. On targets without a C library, Core's
`c_support` exports them (xila-project/core#1219). On hosted targets, the
system C library provides them.

## Local patches

`lfs_dir_traverse` rejects a tag of the in-memory-only
"from" types (`LFS_FROM_MOVE`, `LFS_FROM_USERATTRS`) when it is read from disk:
its buffer is only the 8-byte `struct lfs_diskoff`
placeholder, which the move/attribute handling would read past
(xila-project/core#1281). Such tags only exist as in-memory commit attributes,
so a disk-resident one means the image is corrupt and the traversal now returns
`LFS_ERR_CORRUPT`.

With the Cargo feature `volume_statistics`, `lfs_ctz_traverse`
calculates the number of blocks of a file from its size when the caller is
`lfs_fs_size`. Without this patch, `lfs_fs_size` reads one block for each two
blocks of data on the volume. With it, the call reads the metadata only
(xila-project/core#1177). The result is the same. The call does not find damage
in the data blocks of a file.

`lfs_dir_getslice` finds the entry that follows a moved entry.
A rename between two directories needs two commits. Between them, LittleFS from
version 2.9.1 also hid the next entry of the old directory. The scan for free
blocks then did not see the data of that file, and a later write could replace
it. After a power cut between the two commits, the file was missing until the
first change of the volume. The patch is the change of
littlefs-project/littlefs#1232, which is not merged. Remove it when an update of
LittleFS contains it.

The scan for free blocks waits while a directory is between two
blocks (xila-project/core#1575). To move a directory, LittleFS first writes the
new block in the parent, then in the list of all directories. The scan follows
the list only. After a power cut between the two commits, the scan did not see
the files that only the new block names, and a later write could replace their
data. The field `desynced` of `lfs_t` records this state from the first commit,
or from a mount that finds it, until the second commit or the repair:

- `lfs_alloc` gives the blocks that it knows, but does not start a scan. It
  returns `LFS_ERR_NOSPC`, and LittleFS then writes the directory to its present
  blocks. Wear levelling moves it at a later time.
- `lfs_dir_compact` does not report a move when the directory did not move.
  Without this, the commit does not contain the global state, and a second power
  cut can delete another file.
- `lfs_dir_compact` lets `lfs_alloc` scan for one block when it must replace a
  damaged block. Without this, the volume accepts no change until a format. It
  then drops the window of this scan, but keeps its position, so that the next
  scan does not offer the same block again.
- `lfs_fs_deorphan` repairs an entry of the list one time only in each pass.
  After renames of nested directories, two directories can name the same
  directory, and LittleFS then repaired the entry without end. This also occurs
  without a power cut.

Limit: the scan for the replacement of a damaged block can offer a block of a
file that only the new directory block names. The file is then lost, and in rare
cases each later scan fails, so that the volume accepts no change. This needs a
power cut between the two commits and damaged blocks at the repair. The upstream
project has no correction for these faults.

A rename to another directory also removes a pair that the
rename makes empty (xila-project/core#1576). When the target directory moves to
another block, LittleFS updates the pair before it in the list, and deletes the
moved entry in the same commit. If that pair is then empty, LittleFS used a null
pointer. `lfs_dir_dropcommit` contains the removal of an empty pair, for both
places that need it. littlefs-project/littlefs#1241 corrects the null pointer
only: an empty pair then stays in a source directory with more than one pair, and
this directory cannot be removed. Remove the patch when an update of LittleFS
corrects both.

A removed file that is still open keeps no pair (xila-project/core#1659). After a
commit that deletes an entry, `lfs_dir_relocatingcommit` gives the handles of this
entry a null pair, and moves the other handles to the pair that now holds their
entry. Upstream then also moved the handle without a pair to the next pair of a
directory with more than one pair. The next synchronization or the close of the
removed file wrote its data to another file and returned success. The same
occurred when a rename replaced an open file. littlefs-project/littlefs#1237 and
littlefs-project/littlefs#1249 are the upstream proposals. Remove the patch when
an update of LittleFS contains one of them.

`lfs_dir_split` does not write the global state in the new pair
(xila-project/core#1610). If the directory also moves to another block, only its
new block names the new pair, and the list of directories does not contain them
yet. After a power cut at that time, the record of a pending rename was lost, and
the file had the old name and the new name. The commit that makes the new pair
visible now contains the state.

A change of an attribute first completes a pending rename, as
each other change does (xila-project/core#1611). While a rename is pending, the
search returns the number of an entry without the moved entry before it. After a
power cut during a rename, the first change of an attribute thus went to another
file of the directory.

Limit: after a device error in the repair of a pending rename, the next change can
do the repair a second time and delete another file (xila-project/core#1620).
`FileSystem` in `libraries/little_fs` prevents this. It completes a pending rename
at the mount, and mounts the volume again after a failed repair. Another user of
LittleFS must do the same.

`lfs_dir_fetchmatch` counts the moved entry when it decides if the
search continues in the next pair of a directory (xila-project/core#1612). After
a power cut during a rename, a file that was removed and created again could be
missing until the first change of the volume. The patch of
`lfs_dir_getslice` does not correct this.
