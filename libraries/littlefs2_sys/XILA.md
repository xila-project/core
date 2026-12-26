This copy of `littlefs2-sys` is based on Xila's upstream fork at
`2c2aab090f7592d79eec991656c03797d1a22c8f`. It contains the source files
needed for both upstream LittleFS variants and their BSD licenses. Its build
script defaults to Core's `libraries/little_fs/include/little_fs_config.h`,
while retaining the `LITTLEFS_CONFIG` override for downstream targets.

The `tinyrlibc` feature is removed. LittleFS calls `strcpy`, `strchr`,
`strspn` and `strcspn`. On targets without a C library, Core's
`c_support` exports them (xila-project/core#1219). On hosted targets, the
system C library provides them.

## Local patches

Both `littlefs/` and `littlefs-patched/` reject a tag of the in-memory-only
"from" types (`LFS_FROM_MOVE`, `LFS_FROM_USERATTRS`) when it is read from disk
in `lfs_dir_traverse`: its buffer is only the 8-byte `struct lfs_diskoff`
placeholder, which the move/attribute handling would read past
(xila-project/core#1281). Such tags only exist as in-memory commit attributes,
so a disk-resident one means the image is corrupt and the traversal now returns
`LFS_ERR_CORRUPT`.

In both copies, with the Cargo feature `volume_statistics`, `lfs_ctz_traverse`
calculates the number of blocks of a file from its size when the caller is
`lfs_fs_size`. Without this patch, `lfs_fs_size` reads one block for each two
blocks of data on the volume. With it, the call reads the metadata only
(xila-project/core#1177). The result is the same. The call does not find damage
in the data blocks of a file.

In both copies, `lfs_dir_getslice` finds the entry that follows a moved entry.
A rename between two directories needs two commits. Between them, LittleFS from
version 2.9.1 also hid the next entry of the old directory. The scan for free
blocks then did not see the data of that file, and a later write could replace
it. After a power cut between the two commits, the file was missing until the
first change of the volume. The patch is the change of
littlefs-project/littlefs#1232, which is not merged. Remove it when an update of
LittleFS contains it.

In `littlefs/`, with the Cargo feature `stepped_block_scan`, the function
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
- While a move or an orphan is pending, there are no steps. A scan can then miss
  the blocks of a renamed file.
- After a full window, one pass counts the used blocks of each region of the
  volume. The scan then continues at a region with a free block.

The steps must mark the same blocks as `lfs_fs_traverse_`, with the same flags of
an open file (`LFS_F_DIRTY`, `LFS_F_DUSTY`, `LFS_F_WRITING`, `LFS_F_INLINE`). A
missed block can lose data without an error. Compare the two functions after an
update of LittleFS. `lfs_scan_pairs` and `lfs_scan_files` use the rules of its two
loops, but the order of the blocks is different. LittleFS 3 (branch `v3-alpha`) has steps in
`lfs3_fs_gc` with the same rule to start again.
