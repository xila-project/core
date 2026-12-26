//! A rename between two directories needs two commits. Between them, a move is
//! pending: LittleFS hides the old entry, and must still find the next one.

use super::*;
use alloc::vec::Vec;
use core::ffi::{c_int, c_void};
use file_system::{AccessFlags, MemoryDevice, SynchronousOperations};

const BLOCK_SIZE: usize = 512;
const BLOCK_COUNT: usize = 300;
const FILE_COUNT: usize = 6;
const FILE_SIZE: usize = 3000;

fn path(directory: &str, index: usize) -> alloc::string::String {
    alloc::format!("/{directory}/file_{index}")
}

pub(super) fn write(file_system: &FileSystem, path: &str, value: u8) -> Result<()> {
    let path = Path::from_str(path);
    FileSystemOperations::create_file(file_system, path, &Attributes::new())?;
    let mut context = Context::new_empty();
    file_system.lookup_file(&mut context, path, Flags::from(AccessFlags::Write))?;
    let written = file_system.write_sync(&mut context, &[value; FILE_SIZE], 0);
    let closed = BaseOperations::close(file_system, &mut context);
    written.and(closed)
}

pub(super) fn contains(file_system: &FileSystem, path: &str, value: u8) -> bool {
    let mut context = Context::new_empty();
    let path = Path::from_str(path);
    if file_system
        .lookup_file(&mut context, path, Flags::from(AccessFlags::Read))
        .is_err()
    {
        return false;
    }
    let mut data = alloc::vec![0; FILE_SIZE];
    let count = file_system.read_sync(&mut context, &mut data, 0);
    BaseOperations::close(file_system, &mut context).unwrap();
    count == Ok(FILE_SIZE) && data.iter().all(|byte| *byte == value)
}

/// Find a used block that the lookahead window offers to the next write.
pub(super) fn used_block_in_window(file_system: &FileSystem) -> Option<usize> {
    unsafe extern "C" fn mark(data: *mut c_void, block: littlefs::lfs_block_t) -> c_int {
        unsafe { (&mut *data.cast::<Vec<bool>>())[block as usize] = true };
        0
    }
    file_system
        .operation(|native| {
            let block_count = native.block_count as usize;
            let mut used = alloc::vec![false; block_count];
            convert_result(unsafe {
                littlefs::lfs_fs_traverse(native, Some(mark), (&raw mut used).cast())
            })?;
            let window = &native.lookahead;
            Ok((window.next..window.size)
                .filter(
                    |bit| unsafe { *window.buffer.add(*bit as usize / 8) } >> (bit % 8) & 1 == 0,
                )
                .map(|bit| (window.start + bit) as usize % block_count)
                .find(|block| used[*block]))
        })
        .unwrap()
}

/// The second commit of the rename can move its metadata to other blocks. When
/// it needs a scan for free blocks, the scan runs while the move is pending.
#[test]
fn a_rename_keeps_the_data_of_the_next_file() {
    let device = MemoryDevice::<{ BLOCK_SIZE as u32 }>::new_static(BLOCK_SIZE * BLOCK_COUNT);
    for block_cycles in 1..8 {
        for commits in 0..24 {
            for moved in 0..FILE_COUNT - 1 {
                let options = Options::new(64).set_block_cycles(block_cycles);
                let file_system = FileSystem::new_format(device, options).unwrap();
                for directory in ["/old", "/new"] {
                    file_system
                        .create_directory(Path::from_str(directory), &Attributes::new())
                        .unwrap();
                }
                for index in 0..FILE_COUNT {
                    write(&file_system, &path("old", index), index as u8 + 1).unwrap();
                }
                // Change the position in the metadata log.
                for _ in 0..commits {
                    FileSystemOperations::set_attributes(
                        &file_system,
                        Path::from_str(&path("old", FILE_COUNT - 1)),
                        &Attributes::new()
                            .set_permissions(file_system::Permissions::ALL_READ_WRITE),
                    )
                    .unwrap();
                }
                // A new mount has an empty window, so the next block needs a scan.
                drop(file_system);
                let file_system = FileSystem::new(device, options).unwrap();
                file_system
                    .rename(
                        Path::from_str(&path("old", moved)),
                        Path::from_str(&path("new", moved)),
                    )
                    .unwrap();

                let case = alloc::format!("{block_cycles} cycles, {commits} commits, file {moved}");
                assert_eq!(used_block_in_window(&file_system), None, "{case}");
                for index in 0..FILE_COUNT {
                    let directory = if index == moved { "new" } else { "old" };
                    assert!(
                        contains(&file_system, &path(directory, index), index as u8 + 1),
                        "{case}, content of file {index}"
                    );
                }
            }
        }
    }
}
