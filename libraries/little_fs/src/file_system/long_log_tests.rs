extern crate std;

use super::{directory_move_tests::check_list, *};
use alloc::{string::String, vec::Vec};
use core::{
    sync::atomic::{AtomicUsize, Ordering},
    task::{Context as TaskContext, Poll},
};
use file_system::{
    AccessFlags, ControlCommand, ControlCommandIdentifier, DirectBaseOperations,
    DirectSynchronousOperations, DirectoryOperations, MemoryDevice, SynchronousOperations, Time,
    block_device::ERASE,
};
use shared::AnyByLayout;

const BLOCK_SIZE: usize = 4096;
const BLOCK_COUNT: usize = 64;

/// Flash memory: a program operation needs erased bytes. The power goes off in
/// the middle of the operation number `last` (program or erase).
struct Flash {
    memory: MemoryDevice<{ BLOCK_SIZE as u32 }>,
    operations: AtomicUsize,
    last: usize,
}

impl Flash {
    fn new(bytes: Vec<u8>, last: usize) -> &'static Self {
        Box::leak(Box::new(Self {
            memory: MemoryDevice::from_vec(bytes),
            operations: AtomicUsize::new(0),
            last,
        }))
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = alloc::vec![0; BLOCK_SIZE * BLOCK_COUNT];
        DirectSynchronousOperations::read_sync(&self.memory, &mut bytes, 0).unwrap();
        bytes
    }

    fn operations(&self) -> usize {
        self.operations.load(Ordering::Relaxed)
    }

    fn change(&self, bytes: &[u8], position: Size) -> Result<()> {
        let operation = self.operations.fetch_add(1, Ordering::Relaxed) + 1;
        let last = self.last;
        if operation > last {
            return Err(io_error::Kind::InputOutput);
        }
        let stored = if operation == last {
            &bytes[..bytes.len() / 2]
        } else {
            bytes
        };
        DirectSynchronousOperations::write_sync(&self.memory, stored, position)?;
        if operation == last {
            return Err(io_error::Kind::InputOutput);
        }
        Ok(())
    }
}

impl DirectBaseOperations for Flash {
    fn read(
        &self,
        context: &mut TaskContext<'_>,
        buffer: &mut [u8],
        position: Size,
    ) -> Poll<Result<usize>> {
        DirectBaseOperations::read(&self.memory, context, buffer, position)
    }

    fn write(&self, _: &mut TaskContext<'_>, buffer: &[u8], position: Size) -> Poll<Result<usize>> {
        let mut present = alloc::vec![0; buffer.len()];
        DirectSynchronousOperations::read_sync(&self.memory, &mut present, position).unwrap();
        assert!(present.iter().all(|&byte| byte == 0xFF), "not erased");
        Poll::Ready(self.change(buffer, position).map(|()| buffer.len()))
    }

    fn control(
        &self,
        context: &mut TaskContext<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        if command == ERASE::IDENTIFIER {
            let range = ERASE::cast_input(input)?;
            let erased = alloc::vec![0xFF; range.size as usize];
            return Poll::Ready(self.change(&erased, range.position));
        }
        DirectBaseOperations::control(&self.memory, context, command, input, output)
    }
}

impl MountOperations for Flash {}
impl DirectBlockDevice for Flash {}

fn attributes(time: u64) -> Attributes {
    Attributes::new()
        .set_user(users::UserIdentifier::new(7))
        .set_modification(Time::new(time))
}

/// A volume with a long log in `/`, `/small` and `/large`. The entries of
/// `/large` need more than half a block, so its compaction splits it.
fn volume_with_long_logs(options: Options) -> Vec<u8> {
    let flash = Flash::new(alloc::vec![0xFF; BLOCK_SIZE * BLOCK_COUNT], usize::MAX);
    let fs = FileSystem::new_format(flash, options).unwrap();
    for directory in ["/small", "/large"] {
        fs.create_directory(Path::new(directory), &attributes(1))
            .unwrap();
    }
    for index in 0..19 {
        let path = alloc::format!("/large/a_name_of_a_usual_length_{index}");
        fs.save_file(
            Path::new(&path),
            &attributes(index),
            &[index as u8; 9],
            true,
        )
        .unwrap();
    }
    for time in 0..14 {
        for path in ["/file", "/small/file"] {
            fs.save_file(Path::new(path), &attributes(time), &[time as u8; 90], false)
                .unwrap();
        }
    }
    flash.bytes()
}

type State = Vec<(String, u64, Size, Time, Vec<u8>)>;

fn state(fs: &FileSystem) -> State {
    let mut entries = Vec::new();
    for directory in ["/", "/small", "/large"] {
        let mut context = Context::new_empty();
        fs.lookup_directory(&mut context, Path::new(directory))
            .unwrap();
        while let Some(entry) = DirectoryOperations::read(fs, &mut context).unwrap() {
            if entry.name == "." || entry.name == ".." {
                continue;
            }
            let path = alloc::format!("{directory}/{}", entry.name);
            let mut contents = alloc::vec![0; 128];
            let mut size = 0;
            if entry.kind == Kind::File {
                let mut file = Context::new_empty();
                fs.lookup_file(&mut file, Path::new(&path), AccessFlags::Read.into())
                    .unwrap();
                size = SynchronousOperations::read_sync(fs, &mut file, &mut contents, 0).unwrap();
                BaseOperations::close(fs, &mut file).unwrap();
            }
            contents.truncate(size);
            entries.push((path, entry.inode, entry.size, entry.modification, contents));
        }
        DirectoryOperations::close(fs, &mut context).unwrap();
    }
    entries.sort();
    entries
}

/// The state without the compaction: the mount cannot write.
fn state_before(bytes: &[u8], options: Options) -> State {
    state(&FileSystem::new(Flash::new(bytes.to_vec(), 0), options).unwrap())
}

const OPTIONS: Options = Options::new(256).set_block_cycles(500);
const LOGS: [&core::ffi::CStr; 3] = [c"/", c"/small", c"/large"];

fn lengths(fs: &FileSystem) -> [u32; 3] {
    LOGS.map(|path| super::tests::log_length(fs, path))
}

#[test]
fn a_mount_compacts_the_long_logs_one_time() {
    let bytes = volume_with_long_logs(OPTIONS);
    let expected = state_before(&bytes, OPTIONS);
    assert_eq!(expected.len(), 23);
    let before = lengths(&FileSystem::new(Flash::new(bytes.clone(), 0), OPTIONS).unwrap());
    assert!(before.iter().all(|&length| length > 2048), "{before:?}");

    let flash = Flash::new(bytes, usize::MAX);
    let fs = FileSystem::new(flash, OPTIONS).unwrap();
    let after = lengths(&fs);
    assert!(after[..2].iter().all(|&length| length < 600), "{after:?}");
    assert!(after[2] < 2200, "{after:?}");
    assert_eq!(state(&fs), expected);
    drop(fs);

    // The log of a directory with many entries stays longer than the limit. It
    // must not cause an erase at each mount.
    let operations = flash.operations();
    let fs = FileSystem::new(flash, OPTIONS).unwrap();
    assert_eq!(state(&fs), expected);
    assert_eq!(flash.operations(), operations);
}

#[test]
fn a_power_cut_during_the_compaction_keeps_the_files() {
    // With 2 cycles, the compaction also moves directories to other blocks.
    for options in [OPTIONS, OPTIONS.set_block_cycles(2)] {
        let bytes = volume_with_long_logs(options);
        let expected = state_before(&bytes, options);
        let flash = Flash::new(bytes.clone(), usize::MAX);
        drop(FileSystem::new(flash, options).unwrap());
        let operations = flash.operations();
        assert!(operations > 12, "{operations}");

        for last in 1..=operations {
            let flash = Flash::new(bytes.clone(), last);
            let fs = FileSystem::new(flash, options).unwrap();
            assert_eq!(state(&fs), expected, "cut {last}, same mount");
            drop(fs);

            let flash = Flash::new(flash.bytes(), usize::MAX);
            let fs = FileSystem::new(flash, options).unwrap();
            assert_eq!(state(&fs), expected, "cut {last}, next mount");
            let lengths = lengths(&fs);
            assert!(lengths.iter().all(|&length| length < 2200), "{lengths:?}");
            fs.save_file(Path::new("/new"), &attributes(9), b"new", true)
                .unwrap();
            drop(fs);
            let stored = state(&FileSystem::new(flash, options).unwrap());
            assert_eq!(stored.len(), expected.len() + 1);
            assert!(expected.iter().all(|entry| stored.contains(entry)));
        }
    }
}

#[test]
fn a_mount_of_a_full_volume_keeps_the_files() {
    let flash = Flash::new(volume_with_long_logs(OPTIONS), usize::MAX);
    // This mount compacts the logs. Make them long again on a full volume.
    let fs = FileSystem::new(flash, OPTIONS).unwrap();
    let data = [0xEE; BLOCK_SIZE];
    for index in 0.. {
        let path = alloc::format!("/small/{index}");
        match fs.save_file(Path::new(&path), &attributes(1), &data, true) {
            Ok(()) => {}
            Err(error) => {
                assert_eq!(error, io_error::Kind::NoSpace);
                break;
            }
        }
    }
    for time in 0..20 {
        FileSystemOperations::set_attributes(&fs, Path::new("/file"), &attributes(time)).unwrap();
    }
    let long = lengths(&fs)[0];
    drop(fs);
    let bytes = flash.bytes();
    let expected = state_before(&bytes, OPTIONS);

    let fs = FileSystem::new(Flash::new(bytes, usize::MAX), OPTIONS).unwrap();
    assert!(lengths(&fs)[0] < long / 2);
    assert_eq!(state(&fs), expected);
}

/// The mount compacts nested directories and moves them.
#[test]
fn a_mount_that_moves_directories_keeps_the_files() {
    let options = OPTIONS.set_block_cycles(1);
    for changes in 85..110 {
        let case = alloc::format!("{changes} changes");
        let flash = Flash::new(alloc::vec![0xFF; BLOCK_SIZE * BLOCK_COUNT], usize::MAX);
        let fs = FileSystem::new_format(flash, options).unwrap();
        for path in ["/a", "/b"] {
            fs.create_directory(Path::new(path), &attributes(1))
                .unwrap();
        }
        fs.rename(Path::new("/b"), Path::new("/a/b")).unwrap();
        let mut files = [("/a/file", changes), ("/a/b/file", 80)];
        for (path, changes) in files {
            fs.save_file(Path::new(path), &attributes(1), &[0; 40], true)
                .unwrap();
            for time in 0..changes {
                FileSystemOperations::set_attributes(&fs, Path::new(path), &attributes(time))
                    .unwrap();
            }
        }
        drop(fs);

        let operations = flash.operations();
        let fs = FileSystem::new(flash, options).unwrap();
        assert!(flash.operations() > operations, "{case}");
        check_list(&fs, &case);
        for value in 1..=20 {
            let file = &mut files[value as usize % 2];
            fs.save_file(
                Path::new(file.0),
                &attributes(value),
                &[value as u8; 40],
                false,
            )
            .unwrap();
            file.1 = value;
            check_list(&fs, &case);
        }
        for (path, value) in files {
            let mut file = Context::new_empty();
            fs.lookup_file(&mut file, Path::new(path), AccessFlags::Read.into())
                .unwrap();
            let mut contents = [0; 40];
            SynchronousOperations::read_sync(&fs, &mut file, &mut contents, 0).unwrap();
            BaseOperations::close(&fs, &mut file).unwrap();
            assert_eq!(contents, [value as u8; 40], "{case}, {path}");
        }
    }
}
