//! A commit can move a directory, its parent, and the directory before it in the
//! list of directories. LittleFS reads the list again after a move.

use super::interrupted_move_tests::{DEVICE_SIZE, copy, options, restore};
use super::*;
use crate::power_loss::FaultDevice;
use file_system::{AccessFlags, SynchronousOperations};

const DIRECTORIES: [&core::ffi::CStr; 3] = [c"/", c"/a", c"/a/b"];
const FILES: [&str; 3] = ["/file", "/a/file", "/a/b/file"];
/// LittleFS stores such a small file in the log of its directory.
const FILE_SIZE: usize = 24;
const CASES: u32 = 40;
const SAVES: u8 = 60;

/// A volume with nested directories.
fn volume(device: &'static FaultDevice) -> FileSystem {
    device.allow_all();
    let fs = FileSystem::new_format(device, options()).unwrap();
    for path in ["/a", "/b"] {
        fs.create_directory(Path::new(path), &Attributes::new())
            .unwrap();
    }
    fs.rename(Path::new("/b"), Path::new("/a/b")).unwrap();
    for path in FILES {
        save(&fs, path, 0).unwrap();
    }
    fs
}

/// The file that the save number `value` changes: a different order for each case.
fn choose(case: u32, value: u8) -> usize {
    let mixed = (case * 256 + u32::from(value)).wrapping_mul(0x9E37_79B1);
    (mixed >> 16) as usize % FILES.len()
}

fn save(fs: &FileSystem, path: &str, value: u8) -> Result<()> {
    let contents = [value; FILE_SIZE];
    fs.save_file(Path::new(path), &Attributes::new(), &contents, false)
}

/// Replace the damaged blocks of the device with one block in four of the others.
fn damage_other_blocks(device: &FaultDevice, case: u32, value: u8) {
    device.allow_all();
    let first = (Size::from(case) + Size::from(value)) % 4;
    device.damage((2..DEVICE_SIZE as Size / 512).filter(|block| (block + block / 4) % 4 == first));
}

fn read(fs: &FileSystem, path: &str) -> u8 {
    let mut file = Context::new_empty();
    fs.lookup_file(&mut file, Path::new(path), AccessFlags::Read.into())
        .unwrap();
    let mut contents = [0; FILE_SIZE];
    assert_eq!(fs.read_sync(&mut file, &mut contents, 0), Ok(FILE_SIZE));
    BaseOperations::close(fs, &mut file).unwrap();
    assert_eq!(contents, [contents[0]; FILE_SIZE]);
    contents[0]
}

fn check(fs: &FileSystem, values: [u8; 3], case: &str) {
    assert_eq!(FILES.map(|path| read(fs, path)), values, "{case}");
    check_list(fs, case);
}

/// The end of each directory names the present blocks of the next one.
pub(super) fn check_list(fs: &FileSystem, case: &str) {
    let pairs = blocks(fs);
    for [_, next] in pairs {
        let present = pairs.iter().any(|[first, _]| *first == next);
        assert!(
            present || next == [u32::MAX; 2],
            "{case}: list of directories"
        );
    }
}

/// The present blocks of each directory, and those that its end names.
fn blocks(fs: &FileSystem) -> [[[u32; 2]; 2]; 3] {
    DIRECTORIES.map(|path| {
        fs.operation(|native| {
            let mut directory = littlefs::lfs_dir_t::default();
            convert_result(unsafe {
                littlefs::lfs_dir_open(native, &mut directory, path.as_ptr())
            })?;
            let first = directory.m.pair;
            let mut entry = littlefs::lfs_info::default();
            while convert_result(unsafe {
                littlefs::lfs_dir_read(native, &mut directory, &mut entry)
            })? != 0
            {}
            let next = directory.m.tail;
            convert_result(unsafe { littlefs::lfs_dir_close(native, &mut directory) })?;
            Ok([first, next].map(|[a, b]| [a.min(b), a.max(b)]))
        })
        .unwrap()
    })
}

#[test]
fn a_save_that_moves_two_directories_keeps_the_files() {
    let device = FaultDevice::new(DEVICE_SIZE);
    for case in 0..CASES {
        let fs = volume(device);
        let mut values = [0; 3];
        for value in 1..=SAVES {
            let file = choose(case, value);
            save(&fs, FILES[file], value).unwrap();
            values[file] = value;
            check(&fs, values, &alloc::format!("case {case}, save {value}"));
        }
        drop(fs);
        let fs = FileSystem::new(device, options()).unwrap();
        check(&fs, values, &alloc::format!("case {case}, next mount"));
    }
}

#[test]
fn saves_with_damaged_blocks_keep_the_files() {
    let device = FaultDevice::new(DEVICE_SIZE);
    for case in 0..CASES {
        let fs = volume(device);
        let mut values = [0; 3];
        for value in 1..=SAVES {
            let file = choose(case, value);
            damage_other_blocks(device, case, value);
            save(&fs, FILES[file], value).unwrap();
            values[file] = value;
            check(&fs, values, &alloc::format!("case {case}, save {value}"));
        }
    }
}

#[test]
fn a_compaction_that_moves_directories_keeps_the_files() {
    let device = FaultDevice::new(DEVICE_SIZE);
    for case in 0..CASES {
        let fs = volume(device);
        let mut values = [0; 3];
        for value in 1..=SAVES {
            let file = choose(case, value);
            save(&fs, FILES[file], value).unwrap();
            values[file] = value;
            if value % 4 == 0 {
                damage_other_blocks(device, case, value);
                fs.compact().unwrap();
                check(&fs, values, &alloc::format!("case {case}, save {value}"));
            }
        }
    }
}

#[test]
fn a_compaction_with_a_damaged_directory_block_keeps_the_files() {
    let device = FaultDevice::new(DEVICE_SIZE);
    for case in 0..3 * CASES {
        let fs = volume(device);
        let mut values = [0; 3];
        for value in 1..=SAVES {
            let file = choose(case, value);
            save(&fs, FILES[file], value).unwrap();
            values[file] = value;
            if value % 12 == 0 {
                let [present, _] = blocks(&fs)[1];
                device.damage([Size::from(present[case as usize % 2])].into_iter());
                fs.compact().unwrap();
                device.allow_all();
                check(&fs, values, &alloc::format!("case {case}, save {value}"));
            }
        }
    }
}

#[test]
fn a_power_cut_during_a_move_keeps_the_files() {
    let device = FaultDevice::new(DEVICE_SIZE);
    for case in 0..CASES / 10 {
        let fs = volume(device);
        let mut values = [0; 3];
        for value in 1..=SAVES {
            let file = choose(case, value);
            let before = copy(device);
            device.reset_progs();
            save(&fs, FILES[file], value).unwrap();
            let programs = device.progs();
            let after = copy(device);
            for last in 1..programs {
                let case = alloc::format!("case {case}, save {value}, cut {last}");
                restore(device, &before);
                let fs = FileSystem::new(device, options()).unwrap();
                device.reset_progs();
                device.fail_after(last);
                let _ = save(&fs, FILES[file], value);
                drop(fs);
                device.allow_all();
                let fs = FileSystem::new(device, options()).unwrap();
                let mut values = values;
                let present = read(&fs, FILES[file]);
                assert!([values[file], value].contains(&present), "{case}");
                save(&fs, FILES[file], value).unwrap();
                values[file] = value;
                check(&fs, values, &case);
            }
            restore(device, &after);
            values[file] = value;
        }
    }
}
