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

