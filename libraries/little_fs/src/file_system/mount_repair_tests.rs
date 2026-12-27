//! A mount completes a rename that a power cut interrupted. An error in this
//! repair must not make a later change delete another file.

use super::interrupted_move_tests::{copy, mount_without_repair, options, restore};
use super::pending_move_repair_tests::{permissions, volume};
use super::pending_move_tests::{contains, write};
use super::*;
use crate::power_loss::FaultDevice;
use alloc::{string::String, vec::Vec};
use file_system::{AccessFlags, Permissions, SynchronousOperations};

fn is_pending(file_system: &FileSystem) -> bool {
    file_system
        .operation(|native| Ok(native.gdisk.tag & constants::PENDING_RENAME != 0))
        .unwrap()
}

/// Volumes with the files `a` to `d` in `/old`, where a power cut interrupted
/// the rename of `a` to `/new/a`. `prepare` runs before the rename.
fn pending_volumes(prepare: impl FnOnce(&FileSystem)) -> (&'static FaultDevice, Vec<Vec<u8>>) {
    let (device, file_system) = volume();
    for (path, value) in [("/old/a", 1), ("/old/b", 2), ("/old/c", 3), ("/old/d", 4)] {
        write(&file_system, path, value).unwrap();
    }
    prepare(&file_system);
    drop(file_system);

    let image = copy(device);
    let mut pending = Vec::new();
    for programs in 1.. {
        restore(device, &image);
        let file_system = FileSystem::new(device, options()).unwrap();
        device.reset_progs();
        device.fail_after(programs);
        let renamed = file_system.rename(Path::from_str("/old/a"), Path::from_str("/new/a"));
        drop(file_system);
        device.allow_all();
        if renamed.is_ok() {
            break;
        }
        if is_pending(&mount_without_repair(device)) {
            pending.push(copy(device));
        }
    }
    assert!(
        !pending.is_empty(),
        "the power cuts must interrupt a rename"
    );
    (device, pending)
}

fn check_files(file_system: &FileSystem, case: &str) {
    assert_ne!(
        contains(file_system, "/old/a", 1),
        contains(file_system, "/new/a", 1),
        "{case}, a"
    );
    for (path, value) in [("/old/b", 2), ("/old/c", 3), ("/old/d", 4)] {
        assert!(contains(file_system, path, value), "{case}, {path}");
    }
}

fn change(file_system: &FileSystem) -> Result<()> {
    FileSystemOperations::set_attributes(
        file_system,
        Path::from_str("/old/c"),
        &Attributes::new().set_permissions(Permissions::USER_FULL),
    )
}

fn names(file_system: &FileSystem, directory: &mut Context) -> Vec<String> {
    core::iter::from_fn(|| DirectoryOperations::read(file_system, directory).unwrap())
        .map(|entry| entry.name)
        .filter(|name| !name.starts_with('.'))
        .collect()
}

#[test]
fn a_mount_completes_an_interrupted_rename() {
    let (device, images) = pending_volumes(|_| ());
    for image in images {
        restore(device, &image);
        let file_system = FileSystem::new(device, options()).unwrap();
        assert!(!is_pending(&file_system));

        // The first change does not move the entries of an open directory. Read
        // one name only: the next pair of the directory does not change.
        let mut directory = Context::new_empty();
        file_system
            .lookup_directory(&mut directory, Path::from_str("/old"))
            .unwrap();
        let mut listed = Vec::new();
        while listed.is_empty() {
            let entry = DirectoryOperations::read(&file_system, &mut directory)
                .unwrap()
                .unwrap();
            if !entry.name.starts_with('.') {
                listed.push(entry.name);
            }
        }
        change(&file_system).unwrap();
        listed.extend(names(&file_system, &mut directory));
        DirectoryOperations::close(&file_system, &mut directory).unwrap();
        assert_eq!(listed, ["b", "c", "d"]);
        check_files(&file_system, "mounted");
    }
}

/// A read error in the repair can come after the commit is on the disk. The
/// error occurs in the repair at the mount, or in the repair at a change.
#[test]
fn a_failed_repair_does_not_delete_another_file() {
    let (device, images) = pending_volumes(|_| ());
    let mut failed_changes = 0;
    for image in images {
        for error_at_mount in [true, false] {
            for read in 1.. {
                let case = alloc::format!("at mount: {error_at_mount}, read {read}");
                restore(device, &image);
                let file_system = if error_at_mount {
                    device.reset_reads();
                    device.fail_read_at(read);
                    FileSystem::new(device, options())
                } else {
                    let file_system = mount_without_repair(device);
                    device.reset_reads();
                    device.fail_read_at(read);
                    if change(&file_system).is_err() {
                        failed_changes += 1;
                    }
                    Ok(file_system)
                };
                let complete = device.reads() < read;
                device.allow_all();
                // The error can also occur before the volume is mounted.
                if let Ok(file_system) = file_system {
                    change(&file_system).unwrap();
                    check_files(&file_system, &case);
                    drop(file_system);
                    let file_system = FileSystem::new(device, options()).unwrap();
                    check_files(&file_system, &case);
                    assert_eq!(
                        permissions(&file_system, "/old/c"),
                        Permissions::USER_FULL,
                        "{case}"
                    );
                }
                if complete {
                    break;
                }
            }
        }
    }
    assert_ne!(failed_changes, 0, "an error must stop a change");
}

#[test]
fn a_power_cut_in_the_repair_at_the_mount_keeps_all_files() {
    let (device, images) = pending_volumes(|_| ());
    for image in images {
        for programs in 0.. {
            restore(device, &image);
            device.reset_progs();
            device.fail_after(programs);
            drop(FileSystem::new(device, options()).unwrap());
            let complete = device.progs() <= programs;
            device.allow_all();

            let file_system = FileSystem::new(device, options()).unwrap();
            assert!(!is_pending(&file_system));
            check_files(
                &file_system,
                &alloc::format!("{programs} program operations"),
            );
            if complete {
                break;
            }
        }
    }
}

#[test]
fn a_read_only_or_full_volume_mounts_with_an_interrupted_rename() {
    let (device, images) = pending_volumes(|file_system| {
        let mut index = 0;
        while write(file_system, &alloc::format!("/fill_{index}"), 9).is_ok() {
            index += 1;
        }
    });
    for image in images {
        // The device refuses each write while the volume is mounted.
        restore(device, &image);
        device.reset_progs();
        device.fail_after(0);
        let file_system = FileSystem::new(device, options()).unwrap();
        assert!(is_pending(&file_system));
        check_files(&file_system, "read-only");
        assert_eq!(change(&file_system), Err(io_error::Kind::InputOutput));
        check_files(&file_system, "read-only, after a change");
        drop(file_system);

        restore(device, &image);
        let file_system = FileSystem::new(device, options()).unwrap();
        check_files(&file_system, "full");
        assert_eq!(
            write(&file_system, "/new/later", 9),
            Err(io_error::Kind::NoSpace)
        );
        check_files(&file_system, "full, after a change");
    }
}

/// A failed rename leaves the rename pending on the disk. The next operation
/// replaces the mount, the repair of the rename fails, and the operation
/// replaces the mount a second time. A file with write access then lost its
/// data in two replacements: it must never get `Ok`.
#[test]
fn two_replacements_in_one_operation_never_report_lost_data_as_stored() {
    let (device, file_system) = volume();
    for (path, value) in [("/old/a", 1), ("/old/b", 2), ("/old/c", 3), ("/old/d", 4)] {
        write(&file_system, path, value).unwrap();
    }
    drop(file_system);
    let image = copy(device);
    let lost = io_error::Kind::InputOutput;
    let mut cases = 0;
    for programs in 1.. {
        restore(device, &image);
        let file_system = FileSystem::new(device, options()).unwrap();
        let mut writer = Context::new_empty();
        file_system
            .lookup_file(
                &mut writer,
                Path::from_str("/old/b"),
                AccessFlags::Write.into(),
            )
            .unwrap();
        assert_eq!(file_system.write_sync(&mut writer, &[9; 4], 0), Ok(4));

        device.reset_progs();
        device.fail_after(programs);
        let renamed = file_system.rename(Path::from_str("/old/a"), Path::from_str("/new/a"));
        device.allow_all();
        if renamed.is_err() && is_pending(&mount_without_repair(device)) {
            cases += 1;
            let case = alloc::format!("{programs} program operations");
            // The first program operation of the repair fails.
            device.reset_progs();
            device.fail_at(1);
            let _ = change(&file_system);
            assert_ne!(device.progs(), 0, "{case}");
            device.allow_all();

            assert_eq!(
                file_system.write_sync(&mut writer, &[9; 4], 0),
                Err(lost),
                "{case}"
            );
            assert_eq!(file_system.flush_sync(&mut writer), Err(lost), "{case}");
            assert_eq!(
                BaseOperations::close(&file_system, &mut writer),
                Err(lost),
                "{case}"
            );
            change(&file_system).unwrap();
            check_files(&file_system, &case);
        } else {
            let _ = BaseOperations::close(&file_system, &mut writer);
        }
        drop(file_system);
        if renamed.is_ok() {
            break;
        }
    }
    assert_ne!(cases, 0, "the power cuts must interrupt a rename");
}
