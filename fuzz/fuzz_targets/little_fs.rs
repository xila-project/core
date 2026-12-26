#![no_main]

use std::sync::OnceLock;

use file_system::{
    AccessFlags, Attributes, BaseOperations, Context, DirectSynchronousOperations,
    DirectoryOperations, FileSystemOperations, Kind, MemoryDevice, Path, PathOwned,
    SynchronousOperations,
};
use libfuzzer_sys::fuzz_target;
use little_fs::{FileSystem, Options};

testing_support::instantiate_global_allocator!();

/// Block size of the harness device.
const BLOCK_SIZE: u32 = 512;
/// Size of the harness device: 32 blocks.
const DEVICE_SIZE: usize = 32 * BLOCK_SIZE as usize;
/// Cache size, the value that Platforms uses.
const CACHE_SIZE: usize = 256;
/// Bounds of the directory walk, so that one input stays fast.
const MAXIMUM_DEPTH: usize = 8;
const MAXIMUM_ENTRIES: usize = 64;

fn device() -> &'static MemoryDevice<BLOCK_SIZE> {
    static DEVICE: OnceLock<&'static MemoryDevice<BLOCK_SIZE>> = OnceLock::new();
    DEVICE.get_or_init(|| MemoryDevice::new_static(DEVICE_SIZE))
}

// Mount a LittleFS image read from a hostile or corrupted flash device, walk
// its directories, read its files, symbolic links and attributes, then make a
// few changes. The input is the image; missing bytes read as erased flash.
fuzz_target!(|data: &[u8]| {
    let device = device();
    let mut image = vec![0xff; DEVICE_SIZE];
    let length = data.len().min(DEVICE_SIZE);
    image[..length].copy_from_slice(&data[..length]);
    assert_eq!(
        DirectSynchronousOperations::write_sync(device, &image, 0),
        Ok(DEVICE_SIZE)
    );

    let Ok(file_system) = FileSystem::new(device, Options::new(CACHE_SIZE)) else {
        return;
    };
    let mut budget = MAXIMUM_ENTRIES;
    walk(&file_system, PathOwned::root(), 0, &mut budget);

    let path = Path::new("/fuzz");
    if file_system.create_file(path, &Attributes::new()).is_ok() {
        let mut context = Context::new_empty();
        if file_system
            .lookup_file(&mut context, path, AccessFlags::READ_WRITE.into())
            .is_ok()
        {
            let _ = SynchronousOperations::write_sync(&file_system, &mut context, b"fuzz", 0);
            let _ = BaseOperations::close(&file_system, &mut context);
        }
        let _ = file_system.rename(path, Path::new("/fuzz-renamed"));
        let _ = file_system.remove(Path::new("/fuzz-renamed"));
    }
    let _ = file_system.create_directory(Path::new("/fuzz-directory"), &Attributes::new());
});

fn walk(file_system: &FileSystem, directory: PathOwned, depth: usize, budget: &mut usize) {
    let mut context = Context::new_empty();
    if file_system
        .lookup_directory(&mut context, &directory)
        .is_err()
    {
        return;
    }
    let mut children = Vec::new();
    while *budget > 0 {
        let Ok(Some(entry)) = DirectoryOperations::read(file_system, &mut context) else {
            break;
        };
        *budget -= 1;
        if entry.name == "." || entry.name == ".." {
            continue;
        }
        if let Some(path) = directory.clone().append(&entry.name) {
            children.push((path, entry.kind));
        }
    }
    let _ = DirectoryOperations::close(file_system, &mut context);

    for (path, kind) in children {
        let mut attributes = Attributes::new();
        let _ = file_system.get_attributes(&path, &mut attributes);
        match kind {
            Kind::Directory if depth < MAXIMUM_DEPTH => walk(file_system, path, depth + 1, budget),
            Kind::File => read_file(file_system, &path),
            Kind::SymbolicLink => {
                let mut target = [0; 256];
                let _ = file_system.read_symlink(&path, &mut target);
            }
            _ => {}
        }
    }
}

fn read_file(file_system: &FileSystem, path: &Path) {
    let mut context = Context::new_empty();
    if file_system
        .lookup_file(&mut context, path, AccessFlags::Read.into())
        .is_err()
    {
        return;
    }
    let mut buffer = [0; 1024];
    let mut position = 0;
    for _ in 0..4 {
        match SynchronousOperations::read_sync(file_system, &mut context, &mut buffer, position) {
            Ok(0) | Err(_) => break,
            Ok(length) => position += length as u64,
        }
    }
    let _ = BaseOperations::close(file_system, &mut context);
}
