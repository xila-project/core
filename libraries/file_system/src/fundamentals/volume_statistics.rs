use crate::Size;

/// Size and free space of a volume at the time of the request.
///
/// The free space is an estimate and not a reservation:
///
/// - Another task can write to the volume immediately after the request.
/// - A file system writes metadata too. A volume can be full before a program
///   has written [`Self::free_size`] bytes.
/// - The data of an open file can be counted only after a flush.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeStatistics {
    /// Size of one allocation block in bytes.
    pub block_size: u32,
    /// Number of blocks of the volume.
    pub block_count: u64,
    /// Number of blocks that hold no data.
    pub free_block_count: u64,
}

impl VolumeStatistics {
    /// Size of the volume in bytes.
    pub const fn size(&self) -> Size {
        self.block_count.saturating_mul(self.block_size as u64)
    }

    /// Free space of the volume in bytes.
    pub const fn free_size(&self) -> Size {
        self.free_block_count.saturating_mul(self.block_size as u64)
    }
}
