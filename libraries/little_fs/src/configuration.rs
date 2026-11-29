use file_system::DirectBlockDevice;
use io_error::{Kind, Result};

use crate::{Options, callbacks, littlefs};

#[repr(C)]
pub(crate) struct Configuration {
    // Keep this first so the callbacks can recover the device from its address.
    raw: littlefs::lfs_config,
    device: &'static dyn DirectBlockDevice,
}

impl Configuration {
    pub(crate) fn new(
        device: &'static dyn DirectBlockDevice,
        block_size: u32,
        block_count: u32,
        options: Options,
    ) -> Result<Self> {
        const ACCESS_SIZE: u32 = 16;
        // The CTZ pointer check in lfs_init calls lfs_npw2. Its intrinsic
        // implementation requires u32::MAX / (block_size - 8) to be at least 2.
        const MAXIMUM_BLOCK_SIZE: u32 = u32::MAX / 2 + 8;
        let cache_size = u32::try_from(options.cache_size).map_err(|_| Kind::InvalidArgument)?;

        // A block of at least 128 bytes fits all CTZ pointers. The root
        // metadata requires two blocks.
        if !(128..=MAXIMUM_BLOCK_SIZE).contains(&block_size)
            || block_count < 2
            || cache_size == 0
            || !cache_size.is_multiple_of(ACCESS_SIZE)
            || !block_size.is_multiple_of(cache_size)
            // LittleFS converts the lookahead size from bytes to bits.
            || cache_size > u32::MAX / 8
            || options.block_cycles == Some(0)
        {
            return Err(Kind::InvalidArgument);
        }

        // Leave the optional limits and compaction threshold at their defaults.
        Ok(Self {
            raw: littlefs::lfs_config {
                read: Some(callbacks::read_callback),
                prog: Some(callbacks::programm_callback),
                erase: Some(callbacks::erase_callback),
                sync: Some(callbacks::flush_callback),
                read_size: ACCESS_SIZE,
                prog_size: ACCESS_SIZE,
                block_size,
                block_count,
                block_cycles: options.block_cycles.map_or(-1, i32::from),
                cache_size,
                lookahead_size: cache_size,
                ..Default::default()
            },
            device,
        })
    }

    pub(crate) fn as_raw(&self) -> *const littlefs::lfs_config {
        (self as *const Self).cast()
    }

    /// # Safety
    ///
    /// The pointer must refer to the first field of a live configuration.
    pub(crate) unsafe fn device(
        configuration: *const littlefs::lfs_config,
    ) -> &'static dyn DirectBlockDevice {
        unsafe { (*configuration.cast::<Self>()).device }
    }
}

#[cfg(test)]
mod tests {
    use file_system::MemoryDevice;

    use super::{Configuration, Options};

    #[test]
    fn checks_geometry_limits() {
        let device = MemoryDevice::<128>::new_static(256);
        for (block_size, block_count, cache_size, valid) in [
            (112, 2, 16, false),
            (128, 2, 16, true),
            (128, 1, 16, false),
            (128, 2, 0, false),
            (128, 2, 8, false),
            (128, 2, 48, false),
            (128, 2, 128, true),
            (128, 2, 144, false),
            (1 << 31, 2, 16, true),
            ((1 << 31) + 16, 2, 16, false),
            ((1 << 29) - 16, 2, (1 << 29) - 16, true),
            (1 << 29, 2, 1 << 29, false),
        ] {
            assert_eq!(
                Configuration::new(device, block_size, block_count, Options::new(cache_size))
                    .is_ok(),
                valid,
                "block size {block_size}, block count {block_count}, cache size {cache_size}"
            );
        }
    }
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn rejects_cache_size_outside_u32_range() {
        let device = MemoryDevice::<128>::new_static(256);
        let options = Options::new(u32::MAX as usize + 17);
        assert_eq!(
            Configuration::new(device, 128, 2, options).map(drop),
            Err(io_error::Kind::InvalidArgument)
        );
    }
}
