use super::*;
use core::{
    ffi::{c_int, c_void},
    sync::atomic::{AtomicUsize, Ordering},
    task::{Context as TaskContext, Poll},
};
use file_system::{AccessFlags, DirectBaseOperations, MemoryDevice, SynchronousOperations};

const BLOCK_SIZE: usize = 4096;
const BLOCK_COUNT: usize = 2048;

/// A volume of 8 MiB that counts the reads.
struct Storage {
    memory: MemoryDevice<{ BLOCK_SIZE as u32 }>,
    reads: AtomicUsize,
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
        DirectBaseOperations::write(&self.memory, context, buffer, position)
    }

    fn flush(&self, context: &mut TaskContext<'_>) -> Poll<Result<()>> {
        DirectBaseOperations::flush(&self.memory, context)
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

fn initialize() -> (&'static Storage, FileSystem) {
    let storage = Box::leak(Box::new(Storage {
        memory: MemoryDevice::new(BLOCK_SIZE * BLOCK_COUNT),
        reads: AtomicUsize::new(0),
    }));
    let file_system = FileSystem::new_format(storage, Options::new(256)).unwrap();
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

/// Count each used block once, with a read of all the blocks.
fn used_blocks(file_system: &FileSystem) -> u64 {
    unsafe extern "C" fn mark(data: *mut c_void, block: littlefs::lfs_block_t) -> c_int {
        unsafe { (*data.cast::<[bool; BLOCK_COUNT]>())[block as usize] = true };
        0
    }
    let mut used = [false; BLOCK_COUNT];
    file_system
        .operation(|native| {
            convert_result(unsafe {
                littlefs::lfs_fs_traverse(native, Some(mark), (&raw mut used).cast())
            })
        })
        .unwrap();
    used.iter().filter(|used| **used).count() as u64
}

fn assert_exact(file_system: &FileSystem) {
    let statistics = file_system.get_volume_statistics().unwrap();
    assert_eq!(statistics.block_size as usize, BLOCK_SIZE);
    assert_eq!(statistics.block_count as usize, BLOCK_COUNT);
    assert_eq!(
        statistics.block_count - statistics.free_block_count,
        used_blocks(file_system)
    );
}

#[test]
fn free_blocks_match_the_blocks_in_use() {
    let (_, file_system) = initialize();
    assert_exact(&file_system);
    // An empty file, a file in the metadata, and files around the size at
    // which one more block or one more pointer is necessary.
    for size in [0, 10, 300, 4095, 4096, 4097, 8184, 8185, 12_272, 100_000] {
        write_file(&file_system, &alloc::format!("/{size}"), size);
        assert_exact(&file_system);
    }
    for index in 0..40 {
        let directory = alloc::format!("/directory_{index}");
        file_system
            .create_directory(Path::from_str(&directory), &Attributes::new())
            .unwrap();
        write_file(&file_system, &alloc::format!("{directory}/file"), 5000);
    }
    assert_exact(&file_system);
    let before = file_system.get_volume_statistics().unwrap();
    FileSystemOperations::remove(&file_system, Path::from_str("/100000")).unwrap();
    assert_exact(&file_system);
    let after = file_system.get_volume_statistics().unwrap();
    assert_eq!(after.free_block_count - before.free_block_count, 25);
}

#[test]
fn the_size_of_a_file_does_not_change_the_number_of_reads() {
    let (storage, file_system) = initialize();
    let count = || {
        let before = storage.reads.load(Ordering::Relaxed);
        file_system.get_volume_statistics().unwrap();
        storage.reads.load(Ordering::Relaxed) - before
    };
    write_file(&file_system, "/file", BLOCK_SIZE);
    let small = count();
    write_file(&file_system, "/file", 1500 * BLOCK_SIZE);
    let large = count();
    // The metadata log is longer after the second write. A walk through the
    // file would read 750 blocks.
    assert!(large <= small + 16, "{small} reads, then {large} reads");
}

#[test]
fn a_full_volume_has_no_free_block() {
    let (_, file_system) = initialize();
    let mut context = open(&file_system, "/file");
    let data = alloc::vec![7; BLOCK_SIZE];
    let mut position = 0;
    while let Ok(count) = file_system.write_sync(&mut context, &data, position) {
        position += count as Size;
    }
    let statistics = file_system.get_volume_statistics().unwrap();
    assert!(statistics.free_block_count <= 2, "{statistics:?}");
    let _ = BaseOperations::close(&file_system, &mut context);
}
