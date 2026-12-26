//! Count the reads of a scan for free blocks, and check the scan in steps.

use super::*;
use core::{
    sync::atomic::{AtomicUsize, Ordering},
    task::{Context as TaskContext, Poll},
};
use file_system::{AccessFlags, DirectBaseOperations, MemoryDevice, SynchronousOperations};

const BLOCK_SIZE: usize = 4096;
const BLOCK_COUNT: usize = 2048;

/// A volume of 8 MiB that counts the reads. A power cut comes after
/// `writes_left` program operations.
struct Storage {
    memory: MemoryDevice<{ BLOCK_SIZE as u32 }>,
    reads: AtomicUsize,
    writes_left: AtomicUsize,
}

impl DirectBaseOperations for Storage {
    fn read(
        &self,
        context: &mut TaskContext<'_>,
        buffer: &mut [u8],
        position: Size,
    ) -> Poll<Result<usize>> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        DirectBaseOperations::read(&self.memory, context, buffer, position)
    }

    fn write(
        &self,
        context: &mut TaskContext<'_>,
        buffer: &[u8],
        position: Size,
    ) -> Poll<Result<usize>> {
        let left = self.writes_left.load(Ordering::Relaxed);
        if left == 0 {
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        self.writes_left.store(left - 1, Ordering::Relaxed);
        DirectBaseOperations::write(&self.memory, context, buffer, position)
    }

    fn control(
        &self,
        context: &mut TaskContext<'_>,
        command: file_system::ControlCommandIdentifier,
        input: &shared::AnyByLayout,
        output: &mut shared::AnyByLayout,
    ) -> Poll<Result<()>> {
        DirectBaseOperations::control(&self.memory, context, command, input, output)
    }
}

impl MountOperations for Storage {}
impl DirectBlockDevice for Storage {}

impl Storage {
    fn count<T>(&self, operation: impl FnOnce() -> T) -> (usize, T) {
        let before = self.reads.load(Ordering::Relaxed);
        let result = operation();
        (self.reads.load(Ordering::Relaxed) - before, result)
    }
}

fn initialize(cache_size: usize) -> (&'static Storage, FileSystem) {
    let storage = Box::leak(Box::new(Storage {
        memory: MemoryDevice::new(BLOCK_SIZE * BLOCK_COUNT),
        reads: AtomicUsize::new(0),
        writes_left: AtomicUsize::new(usize::MAX),
    }));
    let file_system = FileSystem::new_format(storage, Options::new(cache_size)).unwrap();
    (storage, file_system)
}

fn open(file_system: &FileSystem, path: &str) -> Context {
    let path = Path::from_str(path);
    let _ = FileSystemOperations::create_file(file_system, path, &Attributes::new());
    let mut context = Context::new_empty();
    file_system
        .lookup_file(&mut context, path, Flags::from(AccessFlags::Write))
        .unwrap();
    context
}

fn write_file(file_system: &FileSystem, path: &str, size: usize) {
    let mut context = open(file_system, path);
    let data = alloc::vec![7; size];
    assert_eq!(file_system.write_sync(&mut context, &data, 0), Ok(size));
    BaseOperations::close(file_system, &mut context).unwrap();
}

/// Forget the known free blocks, as a mount does.
fn empty_window(file_system: &FileSystem) {
    file_system
        .operation(|native| {
            native.lookahead.next = 0;
            native.lookahead.size = 0;
            Ok(())
        })
        .unwrap();
}

/// The number of reads of a scan does not depend on the size of the cache. It
/// increases by one read for each two blocks of data.
#[test]
fn block_scan_reads_one_block_for_each_two_blocks_of_data() {
    const MEBIBYTE_BLOCKS: usize = 1024 * 1024 / BLOCK_SIZE;

    for cache_size in [256, 512] {
        let (storage, file_system) = initialize(cache_size);
        let mut output = open(&file_system, "/output");
        let mut reads = alloc::vec::Vec::new();
        for mebibytes in 0..=6 {
            if mebibytes > 0 {
                write_file(
                    &file_system,
                    &alloc::format!("/{mebibytes}"),
                    1024 * 1024 - BLOCK_SIZE,
                );
            }
            empty_window(&file_system);
            let (count, result) =
                storage.count(|| file_system.write_sync(&mut output, &[7; BLOCK_SIZE], 0));
            result.unwrap();
            reads.push(count);
        }
        for pair in reads.windows(2) {
            let difference = pair[1] - pair[0];
            assert!(
                (MEBIBYTE_BLOCKS / 2 - 8..MEBIBYTE_BLOCKS / 2 + 64).contains(&difference),
                "cache {cache_size}: {reads:?}"
            );
        }
        BaseOperations::close(&file_system, &mut output).unwrap();
    }
}

#[cfg(feature = "stepped_block_scan")]
mod stepped {
    use super::{super::pending_move_tests::used_block_in_window, *};

    fn step(file_system: &FileSystem, output: &mut Context) -> Result<bool> {
        file_system.prepare_write(output, 0, BLOCK_SIZE)
    }

    fn finish(file_system: &FileSystem, output: &mut Context) {
        while step(file_system, output).unwrap() {}
        file_system
            .operation(|native| {
                assert!(native.lookahead.size > 0, "the scan has no result");
                Ok(())
            })
            .unwrap();
        assert_eq!(used_block_in_window(file_system), None);
    }

    #[test]
    fn block_scan_steps_are_short_and_the_write_does_not_scan() {
        let (storage, file_system) = initialize(256);
        for index in 0..6 {
            write_file(&file_system, &alloc::format!("/{index}"), 1024 * 1024);
        }
        let mut output = open(&file_system, "/output");
        empty_window(&file_system);

        let mut steps = 0;
        loop {
            let (reads, more) = storage.count(|| step(&file_system, &mut output).unwrap());
            assert!(reads <= 400, "{reads} reads in one step");
            if !more {
                break;
            }
            steps += 1;
        }
        // 1536 blocks of data need 768 reads.
        assert!(steps >= 768 / 64, "{steps} steps");
        assert_eq!(used_block_in_window(&file_system), None);

        let (reads, result) =
            storage.count(|| file_system.write_sync(&mut output, &[7; BLOCK_SIZE], 0));
        result.unwrap();
        assert!(reads <= 32, "the write needed {reads} reads");
        // The current block has space, or the write has no data.
        assert_eq!(
            file_system.prepare_write(&mut output, BLOCK_SIZE as Size, 0),
            Ok(false)
        );
        BaseOperations::close(&file_system, &mut output).unwrap();
    }

    /// Run `change` after each possible number of steps.
    fn change_between_steps(change: impl Fn(&FileSystem, usize)) {
        let (_, file_system) = initialize(256);
        for directory in ["/a", "/b"] {
            file_system
                .create_directory(Path::from_str(directory), &Attributes::new())
                .unwrap();
        }
        for directory in ["a", "b"] {
            for index in 0..3 {
                let path = alloc::format!("/{directory}/{index}");
                write_file(&file_system, &path, 400_000);
            }
        }
        let mut output = open(&file_system, "/output");
        for steps in 0.. {
            empty_window(&file_system);
            let mut complete = false;
            for _ in 0..steps {
                complete = !step(&file_system, &mut output).unwrap();
                if complete {
                    break;
                }
            }
            change(&file_system, steps);
            finish(&file_system, &mut output);
            if complete {
                assert!(steps > 5);
                break;
            }
        }
        BaseOperations::close(&file_system, &mut output).unwrap();
    }

    #[test]
    fn block_scan_steps_find_a_file_that_moves() {
        change_between_steps(|file_system, steps| {
            let paths = ["/a/moved", "/b/moved"].map(Path::from_str);
            if steps == 0 {
                write_file(file_system, "/a/moved", 100_000);
            }
            file_system
                .rename(paths[steps % 2], paths[(steps + 1) % 2])
                .unwrap();
        });
    }

    #[test]
    fn block_scan_steps_find_the_data_of_open_files() {
        let context = core::cell::RefCell::new(None);
        change_between_steps(|file_system, _| {
            let mut context = context.borrow_mut();
            if let Some(mut open) = context.take() {
                BaseOperations::close(file_system, &mut open).unwrap();
            } else {
                let mut new = open(file_system, "/a/open");
                let data = alloc::vec![7; 100_000];
                file_system.write_sync(&mut new, &data, 0).unwrap();
                *context = Some(new);
            }
        });
        core::mem::forget(context);
    }

    /// A reader keeps the blocks that another opening of the file replaced.
    #[test]
    fn block_scan_steps_keep_the_blocks_of_an_old_opening() {
        let (_, file_system) = initialize(256);
        write_file(&file_system, "/shared", 100_000);
        let mut reader = Context::new_empty();
        file_system
            .lookup_file(
                &mut reader,
                Path::from_str("/shared"),
                Flags::from(AccessFlags::Read),
            )
            .unwrap();
        write_file(&file_system, "/shared", 100_000);

        let mut output = open(&file_system, "/output");
        empty_window(&file_system);
        finish(&file_system, &mut output);
        BaseOperations::close(&file_system, &mut output).unwrap();
        BaseOperations::close(&file_system, &mut reader).unwrap();
    }

    /// A reader keeps its blocks after the removal of its file, until the volume
    /// is full (core#1634).
    #[test]
    fn block_scan_steps_keep_the_blocks_of_a_removed_file() {
        const LENGTH: usize = 100_000;

        let (_, file_system) = initialize(256);
        write_file(&file_system, "/removed", LENGTH);
        let mut before = alloc::vec![0; LENGTH];
        let mut after = before.clone();
        let mut reader = Context::new_empty();
        let path = Path::from_str("/removed");
        file_system
            .lookup_file(&mut reader, path, Flags::from(AccessFlags::Read))
            .unwrap();
        file_system.read_sync(&mut reader, &mut before, 0).unwrap();
        file_system.remove(path).unwrap();

        let mut output = open(&file_system, "/output");
        empty_window(&file_system);
        let mut position = 0;
        loop {
            let ready = loop {
                match file_system.prepare_write(&mut output, position, BLOCK_SIZE) {
                    Ok(true) => {}
                    result => break result,
                }
            };
            if ready.is_err()
                || file_system
                    .write_sync(&mut output, &[0xa5; BLOCK_SIZE], position)
                    .is_err()
            {
                break;
            }
            position += BLOCK_SIZE as Size;
        }
        assert!(position > (BLOCK_COUNT - 100) as Size * BLOCK_SIZE as Size);

        file_system.read_sync(&mut reader, &mut after, 0).unwrap();
        assert!(before == after, "a write used a block of the reader");
        let _ = BaseOperations::close(&file_system, &mut output);
        BaseOperations::close(&file_system, &mut reader).unwrap();
    }

    /// Writes between the steps delay a write for four starts of the scan.
    #[test]
    fn block_scan_steps_end_when_another_task_writes() {
        // More than the free blocks, so no scan of another write is sufficient.
        const LENGTH: usize = 128 * BLOCK_SIZE;

        let (_, file_system) = initialize(256);
        for index in 0..7 {
            write_file(&file_system, &alloc::format!("/{index}"), 1024 * 1024);
        }
        write_file(&file_system, "/rest", 180 * BLOCK_SIZE);
        let mut output = open(&file_system, "/output");
        let mut log = open(&file_system, "/log");
        let mut log_size = BLOCK_SIZE / 2;
        let data = [7; BLOCK_SIZE];
        file_system
            .write_sync(&mut log, &data[..log_size], 0)
            .unwrap();

        for append in [false, true] {
            empty_window(&file_system);
            let mut changes = 0;
            while file_system.prepare_write(&mut output, 0, LENGTH).unwrap() {
                if append {
                    // This write programs a block before it allocates one.
                    file_system
                        .write_sync(&mut log, &data, log_size as Size)
                        .unwrap();
                    log_size += BLOCK_SIZE;
                } else {
                    write_file(&file_system, "/other", BLOCK_SIZE / 2);
                }
                changes += 1;
                assert!(changes <= 4, "append {append}: the write does not start");
            }
            assert!(changes > 0, "append {append}: no step");
        }
        BaseOperations::close(&file_system, &mut log).unwrap();
        BaseOperations::close(&file_system, &mut output).unwrap();
    }

    /// A scan can miss the blocks of a file while a move is pending, so there
    /// are no steps until a change repairs the volume.
    #[test]
    fn block_scan_steps_do_not_start_while_a_move_is_pending() {
        let (storage, file_system) = initialize(256);
        for directory in ["/a", "/b"] {
            file_system
                .create_directory(Path::from_str(directory), &Attributes::new())
                .unwrap();
        }
        write_file(&file_system, "/a/file", 100_000);

        // The first commit of the rename is complete, the second one is not.
        storage.writes_left.store(1, Ordering::Relaxed);
        file_system
            .rename(Path::from_str("/a/file"), Path::from_str("/b/file"))
            .unwrap_err();
        drop(file_system);

        // The device refuses the repair of the mount, so the move stays pending.
        storage.writes_left.store(0, Ordering::Relaxed);
        let file_system = FileSystem::new(storage, Options::new(256)).unwrap();
        storage.writes_left.store(usize::MAX, Ordering::Relaxed);
        let pending =
            |native: &mut littlefs::lfs_t| Ok(native.gdisk.tag & constants::PENDING_RENAME != 0);
        assert_eq!(file_system.operation(pending), Ok(true));
        // A file that opens for writing repairs the volume, so open to read.
        let mut output = Context::new_empty();
        file_system
            .lookup_file(
                &mut output,
                Path::from_str("/b/file"),
                Flags::from(AccessFlags::Read),
            )
            .unwrap();
        assert_eq!(step(&file_system, &mut output), Ok(false));
        file_system
            .operation(|native| {
                assert_eq!((native.scan.state, native.lookahead.size), (0, 0));
                Ok(())
            })
            .unwrap();
        BaseOperations::close(&file_system, &mut output).unwrap();

        // The next change repairs the volume, and the steps start again.
        let mut output = open(&file_system, "/output");
        assert_eq!(file_system.operation(pending), Ok(false));
        empty_window(&file_system);
        finish(&file_system, &mut output);
        BaseOperations::close(&file_system, &mut output).unwrap();
    }

    /// While only the parent names the new blocks of a directory, a scan can
    /// miss the blocks of its files (core#1575).
    #[test]
    fn block_scan_steps_do_not_start_while_the_directory_list_is_wrong() {
        let (_, file_system) = initialize(256);
        let mut output = open(&file_system, "/output");
        empty_window(&file_system);
        let set_desynced = |value| {
            file_system
                .operation(|native| {
                    native.desynced = value;
                    Ok(())
                })
                .unwrap();
        };

        set_desynced(true);
        assert_eq!(step(&file_system, &mut output), Ok(false));
        file_system
            .operation(|native| {
                assert_eq!((native.scan.state, native.lookahead.size), (0, 0));
                Ok(())
            })
            .unwrap();

        set_desynced(false);
        finish(&file_system, &mut output);
        BaseOperations::close(&file_system, &mut output).unwrap();
    }

    #[test]
    fn block_scan_steps_report_a_full_volume_and_keep_the_file() {
        let (_, file_system) = initialize(256);
        let mut output = open(&file_system, "/output");
        // Such a write needs at most one new block.
        let data = [7; BLOCK_SIZE / 2];
        let mut position = 0;
        let error = loop {
            let result = loop {
                match file_system.prepare_write(&mut output, position, data.len()) {
                    Ok(true) => (),
                    result => break result,
                }
            };
            if let Err(error) = result {
                break error;
            }
            position += file_system
                .write_sync(&mut output, &data, position)
                .unwrap() as Size;
        };
        assert_eq!(error, io_error::Kind::NoSpace);
        assert!(position > (BLOCK_SIZE * (BLOCK_COUNT - 32)) as Size);
        BaseOperations::close(&file_system, &mut output).unwrap();
        let mut attributes = Attributes::new().set_mask(AttributeFlags::Size);
        FileSystemOperations::get_attributes(
            &file_system,
            Path::from_str("/output"),
            &mut attributes,
        )
        .unwrap();
        assert_eq!(attributes.get_size(), Some(&position));
    }
}
