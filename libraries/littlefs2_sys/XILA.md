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
data. The field `desynced` of `lfs_t` records this state from the start of the move,
or from a mount that finds it, until the second commit or the repair:

- `lfs_dir_compact` moves no other directory for wear levelling. It writes the
  directory to its present blocks, and it moves when its revision count is due again.
- `lfs_alloc` gives the blocks that it knows, but does not start a scan. It
  returns `LFS_ERR_NOSPC`, and LittleFS then does not split the directory.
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

LittleFS reads the list of directories again after a directory moves. One commit can
move a directory, its parent, and the directory before it in the list:

- Only one directory moves for wear levelling in one commit (see `desynced` above).
- A damaged block can still move a second directory. `lfs_fs_parent` then continues
  after the moved directory with its new copy. This covers one damaged block in a
  commit.
- `lfs_fs_compact_pairs` keeps its position in `mlist`, as `lfs_mkdir` does. LittleFS
  updates the directories in `mlist` after each commit.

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

With the Cargo feature `stepped_block_scan`, the function
`lfs_fs_scan_step` does the work of `lfs_alloc_scan` in short steps
(xila-project/core#1496). Other operations can run between two steps:

- The steps keep their position in `lfs_t`, which grows by 24 bytes.
- The lookahead window is empty until the last step. An allocation between two
  steps thus does its own complete scan.
- Each program operation starts the steps again, because a commit can move a
  reference to a part of the tree that the scan already passed. An allocation
  has the same effect. A change of the list of open files starts only that part
  again. After four such changes, the next write that needs the scan does it
  without steps. Only `lfs_fs_scan_step` sets this count to zero.
- While a move or an orphan is pending, or while `desynced` is set, there are no
  steps. A scan can then miss the blocks of a file.
- After a full window, one pass counts the used blocks of each region of the
  volume. The scan then continues at a region with a free block.

The steps must mark the same blocks as `lfs_fs_traverse_`, with the same flags of
an open file (`LFS_F_DIRTY`, `LFS_F_DUSTY`, `LFS_F_WRITING`, `LFS_F_INLINE`). A
missed block can lose data without an error. Compare the two functions after an
update of LittleFS. `lfs_scan_pairs` and `lfs_scan_files` use the rules of its two
loops, but the order of the blocks is different. LittleFS 3 (branch `v3-alpha`) has steps in
`lfs3_fs_gc` with the same rule to start again.

The creation of a directory stores its custom attributes in the same commit
(xila-project/core#1600). `lfs_mkdir` has no attributes, so a second commit
stored them, and a power cut between the two commits left a directory without
attributes. `lfs_mkdir_attributes` is `lfs_mkdir` with an attribute list. The
attributes go in the commit that adds the directory to its parent. It returns
`LFS_ERR_NOSPC` before a write when an attribute is larger than `attr_max`. Its
output `committing` is that of `lfs_file_save`.

`lfs_file_save` creates or replaces a regular file in one commit
(xila-project/core#1600). It writes the contents through a file handle that has
no directory entry (a null metadata pair, the state of a file that was removed
while it was open). The handle is in the list of open files, so the scan for
free blocks sees its blocks. Then one commit stores the name (for a new file),
the structure and the attributes. A power cut before the commit leaves the
previous entry, and the new blocks are free at the next scan, because LittleFS
stores no list of free blocks.

- The function looks the name up before it writes the contents. `LFS_ERR_EXIST`,
  `LFS_ERR_ISDIR`, `LFS_ERR_NOENT` and `LFS_ERR_NAMETOOLONG` thus write nothing.
- A handle with write access on the same entry gives the new error
  `LFS_ERR_BUSY` (-16). The sync of that handle would store its old structure
  again.
- A handle with read access on the same entry is marked `LFS_F_DUSTY` before the
  commit, because a commit that splits the directory changes the pair and the
  identifier of the entry. The handle keeps the previous contents, and the scan
  for free blocks keeps its blocks until it closes.
- The contents come from one buffer. Core limits them to 4,096 bytes.
- The output `committing` tells if an error came after the start of a metadata
  change. The commit can then be on the volume or not, and the state in RAM can
  differ from the volume: Core mounts the volume again and reads the entry.

These changes are local. They are not proposed to the upstream project yet.

An open file keeps its blocks after its removal (xila-project/core#1634).
Upstream sets the metadata pair of such a handle to null, and the scan for free
blocks then does not see its blocks: later writes used them, and the handle read
the data of other files. Three local changes in `lfs.c`:

- `lfs_dir_commit` sets `LFS_F_DUSTY` on a regular file handle when it sets its
  pair to null. The scan for free blocks reads the blocks of a dusty file.
- `lfs_file_sync_` does not clear `LFS_F_DUSTY` of a file with a null pair, and
  does not mark other files from it. All removed files have the same pair, so
  the mark went to a file of another directory that had the same entry number.
  The scan then read data as block numbers and each allocation failed.
- `lfs_file_write_` does not clear `LFS_F_DUSTY` of a file with a null pair.

The blocks are free again when the handle closes.

A handle whose file another handle changed is dusty too, with a pair that is not
null. Upstream clears the mark at its synchronization and at its write, but the
handle still uses its old blocks (xila-project/core#1577). The driver refuses a
write through such a handle. `lfs_file_sync_` of a handle without changes does not
clear the mark, and does not mark the other handles. Upstream does both, also in
`lfs_file_close`. The driver then refused the next write of a program after
another program only read the file. For a change of the owner or the time without a
change of the data, the driver sets `LFS_F_SAME_DATA` during the synchronization.
The other handles then keep their contents too.

A file that grows keeps its earlier blocks when its new block is damaged
(xila-project/core#1654). A block can accept a program operation without storing
it. LittleFS finds this when it reads the data back, and looks for another block.
If the file just got the damaged block, its position is still the end of the block
before. `lfs_fs_traverse_` then took the new block for the block before, and
counted the real one as free. The file could get that block again and overwrite
its own data, and its close returned success. The function now counts one byte
more while the present block is not full, so it starts at the right index.
`lfs_fs_scan_step` still uses the position only: it does not run in the middle of a
write, so it sees this state only for a file whose write failed.

`lfs_dir_getslice` fills the read cache with the complete part of the block that
contains a tag. The function searches from the end of a log to its start, but
`lfs_bd_read` loads the bytes after a position. Each step to an earlier tag was
thus a separate read of 16 bytes from the device. The cache has the same size as
before. The search now reads more bytes, but in much fewer operations.

`lfs_fs_compact_logs` compacts each directory whose log grew by more than
1,024 bytes since its last compaction (decision record 0477). LittleFS compacts a
log only when its block is full, and each path search reads the complete log. The
driver calls the function one time, directly after the mount.

- A compaction writes the log as one commit. `lfs_dir_fetchmatch` stores the length
  of the first commit of a log in the field `first_commit`, so the growth is the rest
  of the log. A directory with many entries thus causes no compaction at each mount.
- `lfs_mount` reads each log already. It sets the field `long_logs` when it finds a
  long one. Without this field set, the function reads and writes nothing.
- `lfs_fs_compact_pairs` is the loop of `lfs_fs_gc`, for both functions: an empty
  commit to a directory that is marked as not erased. `lfs_fs_gc` compares the
  complete length of a log with its threshold, reads all logs again at each call and
  scans for free blocks.
- A log in a block of 1,024 bytes or less cannot grow that much, so nothing changes
  there.

The field `commit_failed` of `lfs_t` records that a commit stopped
(`lfs_dir_orphaningcommit`). The commit can then be on the volume or not, and the
state in RAM can differ from the volume, for example when the directory moved to
other blocks. Without a new mount, a later operation returned success, but its
data was not on the volume. LittleFS uses the field only to restore its earlier
value. The driver `libraries/little_fs` mounts the volume again before the next
operation. Only `lfs_init` clears the field. These errors set it:

- each error but `LFS_ERR_NOSPC`;
- `LFS_ERR_NOSPC` after the first step of a commit with more steps. For example,
  a directory moved to a new block, and its parent has no space for the new
  address. The open handles then name a pair that the volume does not name;
- `LFS_ERR_NOSPC` while `gdelta` is not zero. A removed pair gave its part of the
  global state to `gdelta`, and no commit stored it. A second try adds the part
  again, which cancels it. The next commit then wrote a rename that was complete
  as a pending one, and the next mount deleted another file;
- `LFS_ERR_NOSPC` of `lfs_dir_compact` for a superblock pair that does not store
  the data. `lfs_dir_split` can have moved the root in RAM before;
- each error of `lfs_remove_` when it takes the empty pair of a directory from the
  list. `lfs_fs_preporphans` already removed the count of the pair in RAM, so the
  next commit removed the count on the volume, no mount looked for the pair, and
  its two blocks stayed in use.

Another `LFS_ERR_NOSPC` does not set the field: nothing changed, and a full volume
must not stop the open files.

`lfs_remove_` searches the list (`lfs_fs_pred`) before `lfs_fs_preporphans` changes
this count. Upstream does it after. An error of the search, for example a damaged
directory, then keeps the count, and the next change removes the pair. The mount
stays, so the reads and the open files continue.

The flag `LFS_F_DETACHED` of `lfs.h` is for the driver `libraries/little_fs`
only (xila-project/core#1629). LittleFS does not read or change it. After an
error during a commit, the driver mounts the volume again and moves the list of
open handles (`mlist`) from the old `lfs_t` to the new one. It gives each handle
a null metadata pair, the state of an open file that was removed. A file with
write access gets this flag and `LFS_F_INLINE`. A file without write access gets
`LFS_F_DUSTY`. This depends on these properties of LittleFS, to check at each
update:

- no function writes a file whose metadata pair is null, and no commit changes
  such a handle;
- the scan for free blocks reads the blocks of a file with `LFS_F_DUSTY`, and
  not those of a file with `LFS_F_INLINE`;
- a file with a null pair keeps `LFS_F_DUSTY` and marks no other file (the
  changes above);
- `lfs_file_close` and `lfs_dir_close` accept a handle of the list of another
  mount of the same volume.
