//! A power loss between the two commits of a rename leaves a pending move. The
//! volume must stay correct before and during the repair at the first change.

use super::interrupted_move_tests::{
    DEVICE_SIZE, commit, copy, mount_without_repair, options, restore,
};
use super::pending_move_tests::{contains, write};
use super::*;
use crate::power_loss::FaultDevice;
use file_system::{AttributeFlags, Permissions};

pub(super) fn volume() -> (&'static FaultDevice, FileSystem) {
    let device = FaultDevice::new(DEVICE_SIZE);
    let file_system = FileSystem::new_format(device, options()).unwrap();
    for directory in ["/new", "/old"] {
        file_system
            .create_directory(Path::from_str(directory), &Attributes::new())
            .unwrap();
    }
    (device, file_system)
}

/// Stop a rename after each number of program operations. After each stop, mount
/// the volume again without a repair and call `check` with the number of program operations.
fn interrupt_rename(
    device: &'static FaultDevice,
    [old, new]: [&str; 2],
    mut check: impl FnMut(&FileSystem, usize),
) {
    let image = copy(device);
    for programs in 1.. {
        restore(device, &image);
        let file_system = FileSystem::new(device, options()).unwrap();
        device.reset_progs();
        device.fail_after(programs);
        let renamed = file_system.rename(Path::from_str(old), Path::from_str(new));
        drop(file_system);
        device.allow_all();
        if renamed.is_ok() {
            break;
        }
        check(&mount_without_repair(device), programs);
    }
    restore(device, &image);
}

/// The target directory gets a second pair and moves to other blocks in the
/// same commit. The record of the pending move must not be in the second pair
/// only, because the list of directories does not contain it yet.
#[test]
fn an_interrupted_rename_leaves_one_name() {
    for file_count in 2..=3 {
        let (device, file_system) = volume();
        write(&file_system, "/old/moved", 1).unwrap();
        for index in 0..file_count {
            write(&file_system, &alloc::format!("/new/{index:044}"), 2).unwrap();
        }
        drop(file_system);

        for commits in 0..20 {
            interrupt_rename(
                device,
                ["/old/moved", "/new/moved"],
                |file_system, programs| {
                    assert_ne!(
                        contains(file_system, "/old/moved", 1),
                        contains(file_system, "/new/moved", 1),
                        "{file_count} files, {commits} commits, {programs} program operations"
                    );
                },
            );
            commit(device, &alloc::format!("/new/{:044}", 0));
        }
    }
}

pub(super) fn permissions(file_system: &FileSystem, path: &str) -> Permissions {
    let mut attributes = Attributes::new().set_mask(AttributeFlags::Permissions);
    FileSystemOperations::get_attributes(file_system, Path::from_str(path), &mut attributes)
        .unwrap();
    *attributes.get_permissions().unwrap()
}

/// While a move is pending, the number of an entry in LittleFS is one less than
/// on the volume. A change with this number goes to the entry before it.
#[test]
fn an_attribute_change_after_an_interrupted_rename_changes_the_right_file() {
    let (device, file_system) = volume();
    for path in ["/old/a", "/old/b", "/old/c"] {
        write(&file_system, path, 1).unwrap();
    }
    drop(file_system);

    for commits in 0..20 {
        interrupt_rename(device, ["/old/a", "/new/a"], |file_system, programs| {
            let case = alloc::format!("{commits} commits, {programs} program operations");
            let unchanged = permissions(file_system, "/old/b");
            assert_ne!(unchanged, Permissions::USER_FULL);
            FileSystemOperations::set_attributes(
                file_system,
                Path::from_str("/old/c"),
                &Attributes::new().set_permissions(Permissions::USER_FULL),
            )
            .unwrap();
            assert_eq!(permissions(file_system, "/old/b"), unchanged, "{case}");
            assert_eq!(
                permissions(file_system, "/old/c"),
                Permissions::USER_FULL,
                "{case}"
            );
            assert_ne!(
                contains(file_system, "/old/a", 1),
                contains(file_system, "/new/a", 1),
                "{case}"
            );
        });
        commit(device, "/old/c");
    }
}

/// A file that was removed and created again can be in the next pair of its
/// directory. The search must continue there, also while a move is pending.
#[test]
fn all_files_open_after_an_interrupted_rename() {
    const FILES: [&str; 4] = ["/old/file_0", "/old/file_1", "/old/file_2", "/old/file_3"];
    for created_again in FILES {
        let (device, file_system) = volume();
        for path in FILES {
            write(&file_system, path, 1).unwrap();
        }
        file_system.remove(Path::from_str(created_again)).unwrap();
        write(&file_system, created_again, 1).unwrap();
        drop(file_system);

        for moved in FILES {
            interrupt_rename(device, [moved, "/new/moved"], |file_system, programs| {
                for path in FILES.into_iter().filter(|path| *path != moved) {
                    assert!(
                        contains(file_system, path, 1),
                        "{path}, {created_again} created again, {moved} moved, \
                         {programs} program operations"
                    );
                }
            });
        }
    }
}
