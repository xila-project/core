//! Wear levelling moves a directory to another block. The parent then names
//! the new block before the list of all directories does. A power loss between
//! these two commits must not lose the files that only the new block names.

use super::pending_move_tests::{contains, write};
use super::*;
use crate::power_loss::FaultDevice;
use alloc::{ffi::CString, vec::Vec};
use core::task::Waker;
use file_system::DirectBaseOperations;

const BLOCK_SIZE: usize = 512;
pub(super) const DEVICE_SIZE: usize = BLOCK_SIZE * 150;
/// The number of attribute commits between two moves of a directory is lower.
const COMMIT_COUNT: usize = 24;
/// An operation that needs more program operations does not end.
const OPERATION_LIMIT: usize = 1000;

pub(super) fn options() -> Options {
    Options::new(64).set_block_cycles(1)
}

pub(super) fn copy(device: &FaultDevice) -> Vec<u8> {
    let mut image = alloc::vec![0; DEVICE_SIZE];
    let result = DirectBaseOperations::read(
        device,
        &mut core::task::Context::from_waker(Waker::noop()),
        &mut image,
        0,
    );
    assert_eq!(result, core::task::Poll::Ready(Ok(DEVICE_SIZE)));
    image
}

pub(super) fn restore(device: &FaultDevice, image: &[u8]) {
    device.allow_all();
    let result = DirectBaseOperations::write(
        device,
        &mut core::task::Context::from_waker(Waker::noop()),
        image,
        0,
    );
    assert_eq!(result, core::task::Poll::Ready(Ok(DEVICE_SIZE)));
}

/// Mount a volume while its device refuses each write, so that an interrupted
/// rename stays pending.
pub(super) fn mount_without_repair(device: &'static FaultDevice) -> FileSystem {
    device.reset_progs();
    device.fail_after(0);
    let file_system = FileSystem::new(device, options()).unwrap();
    device.allow_all();
    file_system
}

/// Commit to the directory of the file, to bring it nearer to its next move.
pub(super) fn commit(device: &'static FaultDevice, path: &str) {
    let file_system = FileSystem::new(device, options()).unwrap();
    FileSystemOperations::set_attributes(
        &file_system,
        Path::from_str(path),
        &Attributes::new().set_permissions(file_system::Permissions::ALL_READ_WRITE),
    )
    .unwrap();
}

#[test]
fn an_interrupted_rename_keeps_the_content_of_all_files() {
    let device = FaultDevice::new(DEVICE_SIZE);
    let file_system = FileSystem::new_format(device, options()).unwrap();
    for directory in ["/new", "/old"] {
        file_system
            .create_directory(Path::from_str(directory), &Attributes::new())
            .unwrap();
    }
    for (path, value) in [("/old/x", 1), ("/old/y", 2), ("/new/z", 3)] {
        write(&file_system, path, value).unwrap();
    }
    drop(file_system);

    let mut interrupted_moves = 0;
    for old_commits in 0..COMMIT_COUNT {
        let old_image = copy(device);
        for new_commits in 0..COMMIT_COUNT {
            let image = copy(device);
            for programs in 1.. {
                restore(device, &image);
                let file_system = FileSystem::new(device, options()).unwrap();
                device.reset_progs();
                device.fail_after(programs);
                let renamed =
                    file_system.rename(Path::from_str("/old/x"), Path::from_str("/new/x"));
                drop(file_system);
                device.allow_all();
                if renamed.is_ok() {
                    break;
                }

                let file_system = mount_without_repair(device);
                // The low bits of the tag count the moves to complete.
                let interrupted = file_system
                    .operation(|native| Ok(native.gstate.tag & 0x1ff != 0))
                    .unwrap();
                if !interrupted {
                    continue;
                }
                interrupted_moves += 1;
                let interrupted_image = copy(device);
                // Use all the blocks that LittleFS counts as free.
                let mut index = 0;
                while write(&file_system, &alloc::format!("/fill_{index}"), 9).is_ok() {
                    index += 1;
                }
                assert!(index > 0, "no write after the power loss");

                let case = alloc::format!(
                    "{old_commits} and {new_commits} commits, {programs} program operations"
                );
                assert!(
                    contains(&file_system, "/new/x", 1) || contains(&file_system, "/old/x", 1),
                    "{case}, renamed file"
                );
                assert!(contains(&file_system, "/old/y", 2), "{case}, old directory");
                assert!(contains(&file_system, "/new/z", 3), "{case}, new directory");
                drop(file_system);

                // The repair ends also when it must replace damaged blocks. The
                // write can still find a damaged file, a limit in `XILA.md`.
                restore(device, &interrupted_image);
                let file_system = mount_without_repair(device);
                device.damage_next(2);
                device.reset_progs();
                device.fail_after(OPERATION_LIMIT);
                let written = write(&file_system, "/later", 9);
                assert_ne!(
                    written,
                    Err(io_error::Kind::NoSpace),
                    "{case}, damaged blocks"
                );
                assert!(device.progs() < OPERATION_LIMIT, "{case}, endless repair");
            }
            restore(device, &image);
            commit(device, "/new/z");
        }
        restore(device, &old_image);
        commit(device, "/old/y");
    }
    assert_ne!(interrupted_moves, 0, "the sweep must interrupt a move");
}

/// After these renames, the entries of two directories name the same directory,
/// and the last rename must repair the list of directories. LittleFS repaired
/// it with the one entry, then with the other one, and so on.
#[test]
fn the_repair_of_nested_directories_ends() {
    const RENAMES: &str = "b>c/b a>c/a c/b>b c/a>a a>b/a b/a>c/a c/a>b/a b>c/b c/b>b \
        b/a>c/a c/a>b/a b/a>a a>c/a c/a>b/a b>c/b c/b>b b/a>c/a c>b/c b/c>c c>b/c \
        b/c/a>a b/c>a/c a/c>b/c a>b/c/a b/c>c c>b/c b/c/a>b/a";
    let device = FaultDevice::new(BLOCK_SIZE * 64);
    let configuration = Configuration::new(device, BLOCK_SIZE as u32, 64, options()).unwrap();
    convert_result(unsafe {
        littlefs::lfs_format(&mut littlefs::lfs_t::default(), configuration.as_raw())
    })
    .unwrap();
    // Each step mounts the volume again. The mount of `FileSystem` writes an
    // attribute, which changes the time of the moves.
    let step = |operation: &dyn Fn(*mut littlefs::lfs_t) -> core::ffi::c_int| {
        let mut native = littlefs::lfs_t::default();
        device.allow_all();
        device.reset_progs();
        device.fail_after(OPERATION_LIMIT);
        unsafe {
            convert_result(littlefs::lfs_mount(&mut native, configuration.as_raw())).unwrap();
            let result = convert_result(operation(&mut native));
            convert_result(littlefs::lfs_unmount(&mut native)).unwrap();
            result
        }
    };
    let path = |path: &str| CString::new(path).unwrap();

    for directory in ["a", "b", "c"] {
        let directory = path(directory);
        step(&|native| unsafe { littlefs::lfs_mkdir(native, directory.as_ptr()) }).unwrap();
    }
    for rename in RENAMES.split_whitespace() {
        let (old, new) = rename.split_once('>').unwrap();
        let (old, new) = (path(old), path(new));
        let result =
            step(&|native| unsafe { littlefs::lfs_rename(native, old.as_ptr(), new.as_ptr()) });
        assert_eq!(result, Ok(0), "{rename}");
    }
    for directory in ["b/a", "b/c", "b"] {
        let directory = path(directory);
        let result = step(&|native| unsafe { littlefs::lfs_remove(native, directory.as_ptr()) });
        assert_eq!(result, Ok(0), "{directory:?}");
    }
}
