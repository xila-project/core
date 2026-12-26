//! Wear levelling moves a directory to another block. The parent then names
//! the new block before the list of all directories does. A power loss between
//! these two commits must not lose the files that only the new block names.

use super::pending_move_tests::{contains, write};
use super::*;
use crate::power_loss::FaultDevice;
use alloc::vec::Vec;
use core::task::Waker;
use file_system::DirectBaseOperations;

const BLOCK_SIZE: usize = 512;
const DEVICE_SIZE: usize = BLOCK_SIZE * 150;
/// The number of attribute commits between two moves of a directory is lower.
const COMMIT_COUNT: usize = 24;

fn options() -> Options {
    Options::new(64).set_block_cycles(1)
}

fn copy(device: &FaultDevice) -> Vec<u8> {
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

fn restore(device: &FaultDevice, image: &[u8]) {
    device.allow_all();
    let result = DirectBaseOperations::write(
        device,
        &mut core::task::Context::from_waker(Waker::noop()),
        image,
        0,
    );
    assert_eq!(result, core::task::Poll::Ready(Ok(DEVICE_SIZE)));
}

/// Commit to the directory of the file, to bring it nearer to its next move.
fn commit(device: &'static FaultDevice, path: &str) {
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

                let file_system = FileSystem::new(device, options()).unwrap();
                // The low bits of the tag count the moves to complete.
                let interrupted = file_system
                    .operation(|native| Ok(native.gstate.tag & 0x1ff != 0))
                    .unwrap();
                if !interrupted {
                    continue;
                }
                interrupted_moves += 1;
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
            }
            restore(device, &image);
            commit(device, "/new/z");
        }
        restore(device, &old_image);
        commit(device, "/old/y");
    }
    assert_ne!(interrupted_moves, 0, "the sweep must interrupt a move");
}
