//! LittleFS calls these C callbacks synchronously: they cannot suspend on I/O.
//! Probe the device's polling contract once and cancel its registration. Pending
//! or a short transfer maps to LFS_ERR_IO; asynchronous storage needs a separate
//! bridge rather than a busy loop in this callback.

use core::ffi::{c_int, c_void};
use file_system::{DirectBlockDevice, DirectSynchronousOperations, Size};

use alloc::slice;

use crate::configuration::Configuration;

use super::littlefs;

pub(crate) unsafe extern "C" fn read_callback(
    configuration: *const littlefs::lfs_config,
    block: littlefs::lfs_block_t,
    offset: littlefs::lfs_off_t,
    buffer: *mut c_void,
    size: littlefs::lfs_size_t,
) -> c_int {
    let device = unsafe { Configuration::device(configuration) };

    let buffer = unsafe { slice::from_raw_parts_mut(buffer as *mut u8, size as usize) };

    let block_size = unsafe { configuration.read().block_size };

    let position = block as u64 * block_size as u64 + offset as u64;

    {
        match device.read_sync(buffer, position) {
            Ok(count) if count == buffer.len() => (),

            _ => return littlefs::lfs_error_LFS_ERR_IO,
        }
    }

    0
}

pub(crate) unsafe extern "C" fn programm_callback(
    configuration: *const littlefs::lfs_config,
    block: littlefs::lfs_block_t,
    offset: littlefs::lfs_off_t,
    buffer: *const c_void,
    size: littlefs::lfs_size_t,
) -> c_int {
    let device = unsafe { Configuration::device(configuration) };
    let buffer = unsafe { slice::from_raw_parts(buffer as *const u8, size as usize) };

    let block_size = unsafe { configuration.read().block_size };

    let position = block as u64 * block_size as u64 + offset as u64;

    {
        match device.write_sync(buffer, position) {
            Ok(count) if count == buffer.len() => (),

            _ => return littlefs::lfs_error_LFS_ERR_IO,
        }
    }

    0
}

/// The size of the stack buffer that clears a block of rewritable storage.
const ZEROS_SIZE: usize = 256;

/// Write zeros on a block of rewritable storage.
///
/// This is not inline, so that the buffer uses no stack when the device has an erase.
#[inline(never)]
fn clear_block(device: &dyn DirectBlockDevice, mut position: Size, block_size: usize) -> c_int {
    let zeros = [0; ZEROS_SIZE];
    let mut remaining = block_size;
    while remaining > 0 {
        let length = remaining.min(ZEROS_SIZE);
        match device.write_sync(&zeros[..length], position) {
            Ok(count) if count == length => (),

            _ => return littlefs::lfs_error_LFS_ERR_IO,
        }
        position += length as Size;
        remaining -= length;
    }

    0
}

pub(crate) unsafe extern "C" fn erase_callback(
    configuration: *const littlefs::lfs_config,
    block: littlefs::lfs_block_t,
) -> c_int {
    let device = unsafe { Configuration::device(configuration) };
    let block_size = unsafe { configuration.read().block_size };

    let position = block as u64 * block_size as u64;

    match device.erase(position, block_size as u64) {
        Ok(()) => 0,
        // Rewritable storage has no erase: clear the block instead.
        Err(io_error::Kind::Unsupported) => clear_block(device, position, block_size as usize),
        Err(_) => littlefs::lfs_error_LFS_ERR_IO,
    }
}

pub(crate) unsafe extern "C" fn flush_callback(
    configuration: *const littlefs::lfs_config,
) -> c_int {
    let device = unsafe { Configuration::device(configuration) };
    {
        match device.flush_sync() {
            Ok(()) => (),

            _ => return littlefs::lfs_error_LFS_ERR_IO,
        }
    }

    0
}

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit test counts C callback probes and cancellations"
)]
mod tests {
    use super::*;
    use alloc::{boxed::Box, vec, vec::Vec};
    use core::{
        sync::atomic::{AtomicUsize, Ordering},
        task::{Context as TaskContext, Poll},
    };
    use file_system::{DirectBaseOperations, MemoryDevice, MountOperations, Operation};
    use io_error::Result;

    struct PendingStorage {
        probes: AtomicUsize,
        cancellations: AtomicUsize,
    }
    impl DirectBaseOperations for PendingStorage {
        fn read(&self, _: &mut TaskContext<'_>, _: &mut [u8], _: Size) -> Poll<Result<usize>> {
            self.probes.fetch_add(1, Ordering::SeqCst);
            Poll::Pending
        }
        fn write(&self, _: &mut TaskContext<'_>, _: &[u8], _: Size) -> Poll<Result<usize>> {
            Poll::Pending
        }
        fn cancel_operation(&self, _: Operation) {
            self.cancellations.fetch_add(1, Ordering::SeqCst);
        }
    }
    impl MountOperations for PendingStorage {}
    impl DirectBlockDevice for PendingStorage {}

    #[test]
    fn synchronous_c_callback_cancels_pending_instead_of_spinning() {
        let device = Box::leak(Box::new(PendingStorage {
            probes: AtomicUsize::new(0),
            cancellations: AtomicUsize::new(0),
        }));
        let configuration = Configuration::new(device, 512, 2, crate::Options::new(16)).unwrap();
        let mut bytes = [0; 8];
        assert_eq!(
            unsafe { read_callback(configuration.as_raw(), 0, 0, bytes.as_mut_ptr().cast(), 8) },
            littlefs::lfs_error_LFS_ERR_IO
        );
        assert_eq!(device.probes.load(Ordering::SeqCst), 1);
        assert_eq!(device.cancellations.load(Ordering::SeqCst), 1);
    }

    const BLOCK_SIZE: u32 = 400;

    /// Storage that counts erases and writes; `erasable` selects raw-flash behaviour.
    struct Flash {
        erasable: bool,
        /// The result of the second write, when it does not reach the memory.
        second_write: Option<Poll<Result<usize>>>,
        erases: AtomicUsize,
        writes: AtomicUsize,
        memory: MemoryDevice<BLOCK_SIZE>,
    }
    impl DirectBaseOperations for Flash {
        fn read(&self, _: &mut TaskContext<'_>, _: &mut [u8], _: Size) -> Poll<Result<usize>> {
            Poll::Ready(Ok(0))
        }
        fn write(
            &self,
            cx: &mut TaskContext<'_>,
            buffer: &[u8],
            position: Size,
        ) -> Poll<Result<usize>> {
            if self.writes.fetch_add(1, Ordering::SeqCst) == 1
                && let Some(result) = self.second_write
            {
                return result;
            }
            DirectBaseOperations::write(&self.memory, cx, buffer, position)
        }
        fn control(
            &self,
            _: &mut TaskContext<'_>,
            command: file_system::ControlCommandIdentifier,
            input: &shared::AnyByLayout,
            _: &mut shared::AnyByLayout,
        ) -> Poll<Result<()>> {
            use file_system::{ControlCommand, block_device::ERASE};
            file_system::ready(|| match command {
                ERASE::IDENTIFIER if self.erasable => {
                    let range = ERASE::cast_input(input)?;
                    let size = Size::from(BLOCK_SIZE);
                    assert_eq!((range.position, range.size), (3 * size, size));
                    self.erases.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }
                _ => Err(io_error::Kind::Unsupported),
            })
        }
    }
    impl MountOperations for Flash {}
    impl DirectBlockDevice for Flash {}

    /// Erase block 3. Return the result, the number of erases and of writes, and the
    /// blocks 2 to 4, which contain `0xA5` before the erase.
    fn erase_block_3(
        erasable: bool,
        second_write: Option<Poll<Result<usize>>>,
    ) -> (c_int, usize, usize, Vec<u8>) {
        let device = Box::leak(Box::new(Flash {
            erasable,
            second_write,
            erases: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
            memory: MemoryDevice::from_vec(vec![0xA5; 5 * BLOCK_SIZE as usize]),
        }));
        let options = crate::Options::new(16);
        let configuration = Configuration::new(device, BLOCK_SIZE, 5, options).unwrap();
        let result = unsafe { erase_callback(configuration.as_raw(), 3) };
        let mut blocks = vec![0; 3 * BLOCK_SIZE as usize];
        let position = 2 * Size::from(BLOCK_SIZE);
        let count = device.memory.read_sync(&mut blocks, position).unwrap();
        assert_eq!(count, blocks.len());
        (
            result,
            device.erases.load(Ordering::SeqCst),
            device.writes.load(Ordering::SeqCst),
            blocks,
        )
    }

    /// The blocks 2 to 4 with the first `cleared` bytes of block 3 set to zero.
    fn cleared(cleared: usize) -> Vec<u8> {
        let mut blocks = vec![0xA5; 3 * BLOCK_SIZE as usize];
        blocks[BLOCK_SIZE as usize..][..cleared].fill(0);
        blocks
    }

    #[test]
    fn erase_uses_the_device_erase_when_it_has_one() {
        assert_eq!(erase_block_3(true, None), (0, 1, 0, cleared(0)));
    }

    #[test]
    fn erase_clears_exactly_one_block_on_rewritable_storage() {
        let expected = cleared(BLOCK_SIZE as usize);
        assert_eq!(erase_block_3(false, None), (0, 0, 2, expected));
    }

    #[test]
    fn erase_stops_at_a_write_that_is_not_complete() {
        for result in [
            Poll::Pending,
            Poll::Ready(Err(io_error::Kind::InputOutput)),
            Poll::Ready(Ok(0)),
            Poll::Ready(Ok(100)),
        ] {
            let expected = (littlefs::lfs_error_LFS_ERR_IO, 0, 2, cleared(ZEROS_SIZE));
            assert_eq!(erase_block_3(false, Some(result)), expected);
        }
    }
}
