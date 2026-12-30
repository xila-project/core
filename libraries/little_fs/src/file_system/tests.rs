extern crate std;

use file_system::{AttributeFlags, MemoryDevice, PartitionDevice, SynchronousOperations, Time};
use testing_support::{file_system_tests::FileSystemTestCapabilities, implement_file_system_tests};

use super::*;

const CACHE_SIZE: usize = 256;

testing_support::instantiate_global_allocator!();

fn initialize() -> FileSystem {
    if !log::is_initialized() {
        let _ = log::initialize(&testing_support::logger::Logger);
    }

    let device = Box::leak(Box::new(MemoryDevice::<512>::new(2048 * 512)));

    let options = Options::new(CACHE_SIZE);
    FileSystem::format(device, options).unwrap();

    FileSystem::new(device, options).unwrap()
}

implement_file_system_tests!(
    initialize(),
    FileSystemTestCapabilities {
        readable: AttributeFlags::all().difference(AttributeFlags::Links),
        writable: AttributeFlags::all().difference(AttributeFlags::Size | AttributeFlags::Links),
    }
);

#[test]
fn littlefs_unsupported_attribute_masks_are_rejected_without_mutation() {
    let fs = initialize();
    let file = Path::new("/unsupported-attributes.txt");
    FileSystemOperations::create_file(&fs, file, &Attributes::new()).unwrap();

    let original_permissions = file_system::Permissions::ALL_READ_WRITE;
    FileSystemOperations::set_attributes(
        &fs,
        file,
        &Attributes::new().set_permissions(original_permissions),
    )
    .unwrap();

    for mask in [AttributeFlags::Size, AttributeFlags::Links] {
        let unsupported = Attributes::new().set_size(12).set_links(2).set_mask(mask);
        assert_eq!(
            FileSystemOperations::set_attributes(&fs, file, &unsupported),
            Err(io_error::Kind::Unsupported)
        );
    }

    let mixed = Attributes::new()
        .set_permissions(file_system::Permissions::NONE)
        .set_size(12)
        .set_mask(AttributeFlags::Permissions | AttributeFlags::Size);
    assert_eq!(
        FileSystemOperations::set_attributes(&fs, file, &mixed),
        Err(io_error::Kind::Unsupported)
    );

    let mut actual = Attributes::new().set_mask(AttributeFlags::Permissions);
    FileSystemOperations::get_attributes(&fs, file, &mut actual).unwrap();
    assert_eq!(actual.get_permissions(), Some(&original_permissions));

    let mut file_context = Context::new_empty();
    fs.lookup_file(
        &mut file_context,
        file,
        file_system::AccessFlags::Read.into(),
    )
    .unwrap();
    let mut file_attributes = Attributes::new()
        .set_mask(AttributeFlags::Kind | AttributeFlags::Size | AttributeFlags::Links);
    AttributeOperations::get_attributes(&fs, &mut file_context, &mut file_attributes).unwrap();
    assert_eq!(
        file_attributes.get_mask(),
        AttributeFlags::Kind | AttributeFlags::Size
    );
    assert_eq!(file_attributes.get_kind(), Some(&Kind::File));
    assert_eq!(file_attributes.get_size(), Some(&0));
    assert_eq!(
        AttributeOperations::set_attributes(&fs, &mut file_context, &Attributes::new().set_size(8),),
        Err(io_error::Kind::Unsupported)
    );
    BaseOperations::close(&fs, &mut file_context).unwrap();

    let directory = Path::new("/unsupported-attributes-dir");
    FileSystemOperations::create_directory(&fs, directory, &Attributes::new()).unwrap();
    let mut path_directory_attributes = Attributes::new()
        .set_mask(AttributeFlags::Kind | AttributeFlags::Size | AttributeFlags::Links);
    FileSystemOperations::get_attributes(&fs, directory, &mut path_directory_attributes).unwrap();
    assert_eq!(path_directory_attributes.get_mask(), AttributeFlags::Kind);

    let mut directory_context = Context::new_empty();
    fs.lookup_directory(&mut directory_context, directory)
        .unwrap();
    let mut directory_attributes = Attributes::new()
        .set_mask(AttributeFlags::Kind | AttributeFlags::Size | AttributeFlags::Links);
    AttributeOperations::get_attributes(&fs, &mut directory_context, &mut directory_attributes)
        .unwrap();
    assert_eq!(directory_attributes.get_mask(), AttributeFlags::Kind);
    assert_eq!(directory_attributes.get_kind(), Some(&Kind::Directory));
    assert_eq!(
        AttributeOperations::set_attributes(
            &fs,
            &mut directory_context,
            &Attributes::new().set_mask(AttributeFlags::Kind),
        ),
        Err(io_error::Kind::Unsupported)
    );
    AttributeOperations::set_attributes(&fs, &mut directory_context, &Attributes::new()).unwrap();
    DirectoryOperations::close(&fs, &mut directory_context).unwrap();

    assert_eq!(
        FileSystemOperations::set_attributes(
            &fs,
            Path::new("/missing-attributes.txt"),
            &Attributes::new().set_permissions(file_system::Permissions::NONE),
        ),
        Err(io_error::Kind::NotFound)
    );
}

#[test]
fn littlefs_rejects_unsupported_attribute_all_mask_without_mutation() {
    let fs = initialize();
    let file = Path::new("/all-attributes.txt");
    FileSystemOperations::create_file(&fs, file, &Attributes::new()).unwrap();
    let original = file_system::Permissions::ALL_READ_WRITE;
    FileSystemOperations::set_attributes(&fs, file, &Attributes::new().set_permissions(original))
        .unwrap();

    let unsupported = Attributes::new()
        .set_permissions(file_system::Permissions::NONE)
        .set_inode(999)
        .set_mask(AttributeFlags::all());
    assert_eq!(
        FileSystemOperations::set_attributes(&fs, file, &unsupported),
        Err(io_error::Kind::Unsupported)
    );

    let mut after_rejection = Attributes::new().set_mask(AttributeFlags::Permissions);
    FileSystemOperations::get_attributes(&fs, file, &mut after_rejection).unwrap();
    assert_eq!(after_rejection.get_permissions(), Some(&original));
}

#[test]
fn an_open_directory_has_the_attributes_of_its_path() {
    let fs = initialize();
    for (index, path) in ["/", "/first", "/first/second"].into_iter().enumerate() {
        let path = Path::new(path);
        if index > 0 {
            FileSystemOperations::create_directory(&fs, path, &Attributes::new()).unwrap();
        }
        let mut open = Context::new_empty();
        fs.lookup_directory(&mut open, path).unwrap();
        // A change of the path after the opening is visible too.
        let value = index as u64 + 1;
        let expected = Attributes::new()
            .set_inode(value)
            .set_creation(Time::new(value + 10))
            .set_modification(Time::new(value + 20))
            .set_access(Time::new(value + 30))
            .set_status(Time::new(value + 40))
            .set_user(users::UserIdentifier::new(123))
            .set_group(users::GroupIdentifier::new(456))
            .set_permissions(file_system::Permissions::ALL_READ_WRITE)
            .set_kind(Kind::Directory);
        FileSystemOperations::set_attributes(&fs, path, &expected).unwrap();

        let mut by_path = Attributes::new().set_mask(AttributeFlags::all());
        FileSystemOperations::get_attributes(&fs, path, &mut by_path).unwrap();
        let mut by_handle = Attributes::new().set_mask(AttributeFlags::all());
        AttributeOperations::get_attributes(&fs, &mut open, &mut by_handle).unwrap();
        for attributes in [&by_path, &by_handle] {
            assert_eq!(attributes.get_mask(), expected.get_mask());
            assert_eq!(attributes.get_inode(), expected.get_inode());
            assert_eq!(attributes.get_creation(), expected.get_creation());
            assert_eq!(attributes.get_modification(), expected.get_modification());
            assert_eq!(attributes.get_access(), expected.get_access());
            assert_eq!(attributes.get_status(), expected.get_status());
            assert_eq!(attributes.get_user(), expected.get_user());
            assert_eq!(attributes.get_group(), expected.get_group());
            assert_eq!(attributes.get_permissions(), expected.get_permissions());
            assert_eq!(attributes.get_kind(), expected.get_kind());
        }
        // Another task that uses the open directory gives an error, not a wait.
        let shared = open
            .get_private_data_of_type::<SharedContext<Directory>>()
            .unwrap()
            .clone();
        let guard = shared.try_lock().unwrap();
        assert_eq!(
            AttributeOperations::get_attributes(&fs, &mut open, &mut by_handle),
            Err(io_error::Kind::WouldBlock)
        );
        drop(guard);
        drop(shared);
        DirectoryOperations::close(&fs, &mut open).unwrap();
    }
}

#[test]
fn path_ownership_updates_every_open_cache_and_survives_close() {
    let fs = initialize();
    let path = Path::new("/owners");
    FileSystemOperations::create_file(&fs, path, &Attributes::new()).unwrap();
    let mut first = Context::new_empty();
    let mut second = Context::new_empty();
    for context in [&mut first, &mut second] {
        fs.lookup_file(context, path, file_system::AccessFlags::READ_WRITE.into())
            .unwrap();
    }
    let owner = users::UserIdentifier::new(123);
    FileSystemOperations::set_attributes(&fs, path, &Attributes::new().set_user(owner)).unwrap();
    for context in [&mut first, &mut second] {
        let mut attributes = Attributes::new().set_mask(AttributeFlags::User);
        AttributeOperations::get_attributes(&fs, context, &mut attributes).unwrap();
        assert_eq!(attributes.get_user(), Some(&owner));
        BaseOperations::close(&fs, context).unwrap();
    }
    let mut attributes = Attributes::new().set_mask(AttributeFlags::User);
    FileSystemOperations::get_attributes(&fs, path, &mut attributes).unwrap();
    assert_eq!(attributes.get_user(), Some(&owner));
}

#[test]
fn ownership_cache_sync_uses_object_identity_after_rename_and_unlink() {
    let fs = initialize();
    let original = Path::new("/old");
    let moved = Path::new("/moved");
    FileSystemOperations::create_file(&fs, original, &Attributes::new()).unwrap();
    let mut open = Context::new_empty();
    fs.lookup_file(
        &mut open,
        original,
        file_system::AccessFlags::READ_WRITE.into(),
    )
    .unwrap();
    // LittleFS detaches live source handles on rename. Reject this
    // unsupported case instead of silently changing their object identity.
    assert_eq!(
        FileSystemOperations::rename(&fs, original, moved),
        Err(io_error::Kind::ResourceBusy)
    );
    BaseOperations::close(&fs, &mut open).unwrap();
    FileSystemOperations::rename(&fs, original, moved).unwrap();
    fs.lookup_file(
        &mut open,
        moved,
        file_system::AccessFlags::READ_WRITE.into(),
    )
    .unwrap();
    FileSystemOperations::create_file(&fs, original, &Attributes::new()).unwrap();
    let owner = users::UserIdentifier::new(123);
    FileSystemOperations::set_attributes(&fs, moved, &Attributes::new().set_user(owner)).unwrap();
    FileSystemOperations::set_attributes(
        &fs,
        original,
        &Attributes::new().set_user(users::UserIdentifier::new(456)),
    )
    .unwrap();
    let mut attributes = Attributes::new().set_mask(AttributeFlags::User);
    AttributeOperations::get_attributes(&fs, &mut open, &mut attributes).unwrap();
    assert_eq!(attributes.get_user(), Some(&owner));
    FileSystemOperations::remove(&fs, moved).unwrap();
    FileSystemOperations::create_file(&fs, moved, &Attributes::new()).unwrap();
    FileSystemOperations::set_attributes(
        &fs,
        moved,
        &Attributes::new().set_user(users::UserIdentifier::new(789)),
    )
    .unwrap();
    AttributeOperations::get_attributes(&fs, &mut open, &mut attributes).unwrap();
    assert_eq!(attributes.get_user(), Some(&owner));
    BaseOperations::close(&fs, &mut open).unwrap();
}

#[test]
fn handle_chmod_after_flush_is_persisted_and_visible_to_other_handles() {
    let fs = initialize();
    let path = Path::new("/chmod");
    FileSystemOperations::create_file(&fs, path, &Attributes::new()).unwrap();
    let mut first = Context::new_empty();
    let mut second = Context::new_empty();
    for context in [&mut first, &mut second] {
        fs.lookup_file(context, path, file_system::AccessFlags::READ_WRITE.into())
            .unwrap();
    }
    SynchronousOperations::flush_sync(&fs, &mut first).unwrap();
    let permissions = file_system::Permissions::USER_READ_WRITE;
    AttributeOperations::set_attributes(
        &fs,
        &mut first,
        &Attributes::new().set_permissions(permissions),
    )
    .unwrap();
    let mut attributes = Attributes::new().set_mask(AttributeFlags::Permissions);
    AttributeOperations::get_attributes(&fs, &mut second, &mut attributes).unwrap();
    assert_eq!(attributes.get_permissions(), Some(&permissions));
    BaseOperations::close(&fs, &mut second).unwrap();
    BaseOperations::close(&fs, &mut first).unwrap();
    FileSystemOperations::get_attributes(&fs, path, &mut attributes).unwrap();
    assert_eq!(attributes.get_permissions(), Some(&permissions));
}

#[test]
fn stale_handle_chmod_cannot_overwrite_another_opens_data() {
    let fs = initialize();
    let path = Path::new("/stale-chmod");
    FileSystemOperations::create_file(&fs, path, &Attributes::new()).unwrap();
    let mut writer = Context::new_empty();
    let mut stale = Context::new_empty();
    for context in [&mut writer, &mut stale] {
        fs.lookup_file(context, path, file_system::AccessFlags::READ_WRITE.into())
            .unwrap();
    }
    SynchronousOperations::flush_sync(&fs, &mut stale).unwrap();
    SynchronousOperations::write_sync(&fs, &mut writer, b"payload", 0).unwrap();
    SynchronousOperations::flush_sync(&fs, &mut writer).unwrap();
    assert_eq!(
        AttributeOperations::set_attributes(
            &fs,
            &mut stale,
            &Attributes::new().set_permissions(file_system::Permissions::ALL_FULL)
        ),
        Err(io_error::Kind::ResourceBusy)
    );
    BaseOperations::close(&fs, &mut stale).unwrap();
    BaseOperations::close(&fs, &mut writer).unwrap();
    let mut check = Context::new_empty();
    fs.lookup_file(&mut check, path, file_system::AccessFlags::Read.into())
        .unwrap();
    let mut bytes = [0; 7];
    assert_eq!(
        SynchronousOperations::read_sync(&fs, &mut check, &mut bytes, 0).unwrap(),
        7
    );
    assert_eq!(&bytes, b"payload");
    BaseOperations::close(&fs, &mut check).unwrap();
}

#[test]
fn filesystem_contents_survive_unmount_and_remount() {
    let device = Box::leak(Box::new(MemoryDevice::<512>::new(2048 * 512)));
    let options = Options::new(CACHE_SIZE);
    FileSystem::format(device, options).unwrap();

    let file_system = FileSystem::new(device, options).unwrap();
    let directory = Path::new("/persistent");
    let file = Path::new("/persistent/data");
    FileSystemOperations::create_directory(&file_system, directory, &Attributes::new()).unwrap();
    FileSystemOperations::create_file(&file_system, file, &Attributes::new()).unwrap();

    let mut context = Context::new_empty();
    file_system
        .lookup_file(&mut context, file, file_system::AccessFlags::Write.into())
        .unwrap();
    let expected = b"littlefs remount";
    assert_eq!(
        file_system.write_sync(&mut context, expected, 0).unwrap(),
        expected.len()
    );
    BaseOperations::close(&file_system, &mut context).unwrap();

    drop(file_system);

    let file_system = FileSystem::new(device, options).unwrap();
    let mut context = Context::new_empty();
    file_system
        .lookup_file(&mut context, file, file_system::AccessFlags::Read.into())
        .unwrap();
    let mut actual = [0; 16];
    assert_eq!(
        SynchronousOperations::read_sync(&file_system, &mut context, &mut actual, 0).unwrap(),
        expected.len()
    );
    assert_eq!(&actual, expected);
    BaseOperations::close(&file_system, &mut context).unwrap();
}

#[test]
fn special_permission_bits_survive_unmount_and_remount() {
    let device = Box::leak(Box::new(MemoryDevice::<512>::new(2048 * 512)));
    FileSystem::format(device, Options::new(CACHE_SIZE)).unwrap();

    let file_system = FileSystem::new(device, Options::new(CACHE_SIZE)).unwrap();
    let directory = Path::new("/shared");
    FileSystemOperations::create_directory(&file_system, directory, &Attributes::new()).unwrap();
    FileSystemOperations::set_attributes(
        &file_system,
        directory,
        &Attributes::new().set_permissions(file_system::Permissions::SHARED_DIRECTORY),
    )
    .unwrap();
    MountOperations::unmount(&file_system).unwrap();
    drop(file_system);

    let file_system = FileSystem::new(device, Options::new(CACHE_SIZE)).unwrap();
    let mut attributes = Attributes::new().set_mask(AttributeFlags::Permissions);
    FileSystemOperations::get_attributes(&file_system, directory, &mut attributes).unwrap();
    assert_eq!(
        attributes.get_permissions(),
        Some(&file_system::Permissions::SHARED_DIRECTORY)
    );
    assert_eq!(
        attributes.get_permissions().unwrap().get_special(),
        file_system::Special::STICKY
    );
}

/// Run `close` while a second thread holds the mount of `fs`.
fn close_while_busy(fs: &FileSystem, close: impl FnOnce() -> Result<()>) {
    let (holding, held) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let holder = scope.spawn(move || {
            fs.operation(|_| {
                holding.send(()).unwrap();
                std::thread::sleep(core::time::Duration::from_millis(50));
                Ok(())
            })
        });
        held.recv().unwrap();
        assert_eq!(close(), Ok(()));
        holder.join().unwrap().unwrap();
    });
}

/// A close on a busy mount waits. After an error, the caller frees a handle
/// that LittleFS still links (core#1343).
#[test]
fn close_waits_for_a_busy_mount() {
    let fs = initialize();
    let path = Path::new("/busy");
    FileSystemOperations::create_file(&fs, path, &Attributes::new()).unwrap();
    let mut file = Context::new_empty();
    fs.lookup_file(&mut file, path, file_system::AccessFlags::READ_WRITE.into())
        .unwrap();
    let mut directory = Context::new_empty();
    fs.lookup_directory(&mut directory, Path::ROOT).unwrap();

    close_while_busy(&fs, || BaseOperations::close(&fs, &mut file));
    close_while_busy(&fs, || DirectoryOperations::close(&fs, &mut directory));

    // No handle stays linked, so the next commit does not read freed memory.
    fs.operation(|native| {
        assert!(native.mlist.is_null());
        Ok(())
    })
    .unwrap();
    FileSystemOperations::create_file(&fs, Path::new("/after"), &Attributes::new()).unwrap();
}

/// The number of bytes in the log of the first metadata pair of `path`.
pub(super) fn log_length(fs: &FileSystem, path: &core::ffi::CStr) -> u32 {
    fs.operation(|native| {
        let mut directory = littlefs::lfs_dir_t::default();
        convert_result(unsafe { littlefs::lfs_dir_open(native, &mut directory, path.as_ptr()) })?;
        let length = directory.m.off;
        convert_result(unsafe { littlefs::lfs_dir_close(native, &mut directory) })?;
        Ok(length)
    })
    .unwrap()
}

#[test]
fn compaction_shortens_each_log_and_keeps_the_entries() {
    let device = Box::leak(Box::new(MemoryDevice::<4096>::new(64 * 4096)));
    let options = Options::new(CACHE_SIZE);
    let fs = FileSystem::new_format(device, options).unwrap();
    let attributes = |time| {
        Attributes::new()
            .set_user(users::UserIdentifier::new(7))
            .set_modification(Time::new(time))
    };
    FileSystemOperations::create_directory(&fs, Path::new("/directory"), &attributes(1)).unwrap();
    let paths = ["/first", "/directory/second", "/directory/third"].map(Path::new);
    for path in paths {
        for time in 0..8 {
            fs.save_file(path, &attributes(time), path.as_str().as_bytes(), false)
                .unwrap();
        }
    }
    let state = |fs: &FileSystem| {
        [
            find_entry(fs, Path::ROOT, "directory"),
            find_entry(fs, Path::ROOT, "first"),
            find_entry(fs, Path::new("/directory"), "second"),
            find_entry(fs, Path::new("/directory"), "third"),
        ]
        .map(|entry| (entry.inode, entry.kind, entry.size, entry.modification))
    };
    let expected = state(&fs);
    let mut open = Context::new_empty();
    fs.lookup_file(&mut open, paths[1], file_system::AccessFlags::Read.into())
        .unwrap();
    let logs = [c"/", c"/directory"];
    let before = logs.map(|path| log_length(&fs, path));

    fs.compact().unwrap();
    // The next mount of this configuration must accept the threshold.
    fs.operation(|native| {
        assert_eq!(unsafe { (*native.cfg).compact_thresh }, 0);
        Ok(())
    })
    .unwrap();

    let after = logs.map(|path| log_length(&fs, path));
    for (before, after) in before.into_iter().zip(after) {
        assert!(after < before / 2, "{after} bytes after {before}");
    }
    // The block after the log is erased, so the next change adds to the log.
    FileSystemOperations::set_attributes(&fs, paths[0], &attributes(7)).unwrap();
    assert!(log_length(&fs, logs[0]) > after[0]);

    let mut contents = [0; 32];
    let size = fs.read_sync(&mut open, &mut contents, 0).unwrap();
    assert_eq!(&contents[..size], paths[1].as_str().as_bytes());
    BaseOperations::close(&fs, &mut open).unwrap();
    drop(fs);

    let fs = FileSystem::new(device, options).unwrap();
    assert_eq!(state(&fs), expected);
    for path in paths {
        let mut stored = Attributes::new().set_mask(AttributeFlags::User);
        FileSystemOperations::get_attributes(&fs, path, &mut stored).unwrap();
        assert_eq!(stored.get_user(), Some(&users::UserIdentifier::new(7)));
    }
}

#[test]
fn options_block_cycles_reaches_c_configuration() {
    let device = Box::leak(Box::new(MemoryDevice::<512>::new(2048 * 512)));
    let options = Options::new(CACHE_SIZE).set_block_cycles(500);
    let file_system = FileSystem::new_format(device, options).unwrap();

    let block_cycles = file_system
        .operation(|native| Ok(unsafe { (*native.cfg).block_cycles }))
        .unwrap();
    assert_eq!(block_cycles, 500);
}

#[test]
fn options_none_block_cycles_maps_to_minus_one() {
    let device = Box::leak(Box::new(MemoryDevice::<512>::new(2048 * 512)));
    let options = Options::new(CACHE_SIZE);
    assert_eq!(options.block_cycles, None);
    let file_system = FileSystem::new_format(device, options).unwrap();

    let block_cycles = file_system
        .operation(|native| Ok(unsafe { (*native.cfg).block_cycles }))
        .unwrap();
    assert_eq!(block_cycles, -1);
}

#[test]
fn block_counts_above_32_bits_are_rejected() {
    let base = MemoryDevice::<512>::new_static(512 * 128);
    // A partition can claim more blocks than LittleFS can address without
    // backing them with storage.
    let device: &'static dyn DirectBlockDevice = Box::leak(Box::new(PartitionDevice::new(
        base,
        0,
        (1u64 << 32) + 16,
        512,
    )));
    let options = Options::new(CACHE_SIZE);

    assert_eq!(
        FileSystem::new(device, options).err(),
        Some(io_error::Kind::InvalidArgument)
    );
    assert_eq!(
        FileSystem::format(device, options).err(),
        Some(io_error::Kind::InvalidArgument)
    );
    assert_eq!(
        FileSystem::new_format(device, options).err(),
        Some(io_error::Kind::InvalidArgument)
    );
}

fn find_entry(fs: &FileSystem, directory_path: &Path, name: &str) -> Entry {
    let mut directory = Context::new_empty();
    fs.lookup_directory(&mut directory, directory_path).unwrap();
    let mut found = None;
    while let Some(entry) = DirectoryOperations::read(fs, &mut directory).unwrap() {
        if entry.name == name {
            found = Some(entry);
            break;
        }
    }
    DirectoryOperations::close(fs, &mut directory).unwrap();
    found.unwrap_or_else(|| panic!("entry {name:?} not found in {directory_path:?}"))
}

#[test]
fn directory_listing_reports_file_inode_and_modification_time() {
    let fs = initialize();
    let path = Path::new("/note.txt");
    FileSystemOperations::create_file(&fs, path, &Attributes::new()).unwrap();

    let payload = b"hello littlefs";
    let mut file = Context::new_empty();
    fs.lookup_file(&mut file, path, file_system::AccessFlags::Write.into())
        .unwrap();
    assert_eq!(
        SynchronousOperations::write_sync(&fs, &mut file, payload, 0).unwrap(),
        payload.len()
    );
    SynchronousOperations::flush_sync(&fs, &mut file).unwrap();
    BaseOperations::close(&fs, &mut file).unwrap();

    let initial_mtime = file_system::Time::new(1_700_000_100);
    FileSystemOperations::set_attributes(
        &fs,
        path,
        &Attributes::new()
            .set_inode(42)
            .set_modification(initial_mtime),
    )
    .unwrap();

    let entry = find_entry(&fs, Path::ROOT, "note.txt");
    assert_eq!(entry.inode, 42);
    assert_eq!(entry.kind, Kind::File);
    assert_eq!(entry.size, payload.len() as Size);
    assert_eq!(entry.modification, initial_mtime);

    let updated_mtime = file_system::Time::new(1_700_000_500);
    FileSystemOperations::set_attributes(
        &fs,
        path,
        &Attributes::new().set_modification(updated_mtime),
    )
    .unwrap();

    let updated = find_entry(&fs, Path::ROOT, "note.txt");
    assert_eq!(updated.inode, 42);
    assert_eq!(updated.kind, Kind::File);
    assert_eq!(updated.size, payload.len() as Size);
    assert_eq!(updated.modification, updated_mtime);
}

#[test]
fn directory_listing_reports_subdirectory_inode_and_modification_time() {
    let fs = initialize();
    let root_mtime = file_system::Time::new(1_700_000_000);
    FileSystemOperations::set_attributes(
        &fs,
        Path::ROOT,
        &Attributes::new().set_inode(1).set_modification(root_mtime),
    )
    .unwrap();

    let subdir = Path::new("/folder");
    FileSystemOperations::create_directory(&fs, subdir, &Attributes::new()).unwrap();

    let initial_mtime = file_system::Time::new(1_700_000_200);
    FileSystemOperations::set_attributes(
        &fs,
        subdir,
        &Attributes::new()
            .set_inode(77)
            .set_modification(initial_mtime),
    )
    .unwrap();

    let entry = find_entry(&fs, Path::ROOT, "folder");
    assert_eq!(entry.inode, 77);
    assert_eq!(entry.kind, Kind::Directory);
    assert_eq!(entry.modification, initial_mtime);

    let updated_mtime = file_system::Time::new(1_700_000_900);
    FileSystemOperations::set_attributes(
        &fs,
        subdir,
        &Attributes::new().set_modification(updated_mtime),
    )
    .unwrap();

    let updated = find_entry(&fs, Path::ROOT, "folder");
    assert_eq!(updated.inode, 77);
    assert_eq!(updated.kind, Kind::Directory);
    assert_eq!(updated.modification, updated_mtime);

    let dot = find_entry(&fs, subdir, ".");
    assert_eq!(dot.inode, 77);
    assert_eq!(dot.kind, Kind::Directory);
    assert_eq!(dot.modification, updated_mtime);

    let dot_dot = find_entry(&fs, subdir, "..");
    assert_eq!(dot_dot.inode, 1);
    assert_eq!(dot_dot.kind, Kind::Directory);
    assert_eq!(dot_dot.modification, root_mtime);
}

#[test]
fn each_new_entry_gets_an_inode_that_stays_and_is_not_used_again() {
    let device = MemoryDevice::<512>::new_static(512 * 128);
    let options = Options::new(CACHE_SIZE);
    FileSystem::format(device, options).unwrap();
    let inode = |fs: &FileSystem, path: &str| {
        let mut attributes = Attributes::new().set_mask(AttributeFlags::Inode);
        FileSystemOperations::get_attributes(fs, Path::new(path), &mut attributes).unwrap();
        *attributes.get_inode().unwrap()
    };

    let fs = FileSystem::new(device, options).unwrap();
    FileSystemOperations::create_file(&fs, Path::new("/first"), &Attributes::new()).unwrap();
    FileSystemOperations::create_directory(&fs, Path::new("/second"), &Attributes::new()).unwrap();
    // An open can create the file too.
    let flags = Flags::new(
        file_system::AccessFlags::Write,
        Some(CreateFlags::CREATE_EXCLUSIVE),
        None,
    );
    let mut file = Context::new_empty();
    fs.lookup_file(&mut file, Path::new("/third"), flags)
        .unwrap();
    BaseOperations::close(&fs, &mut file).unwrap();

    let mut inodes = ["/", "/first", "/second", "/third"].map(|path| inode(&fs, path));
    assert_eq!(inodes[0], 1 << 32);
    inodes.sort_unstable();
    assert!(
        inodes.windows(2).all(|pair| pair[0] < pair[1]),
        "{inodes:?}"
    );

    let first = inode(&fs, "/first");
    let mut file = Context::new_empty();
    fs.lookup_file(
        &mut file,
        Path::new("/first"),
        file_system::AccessFlags::Write.into(),
    )
    .unwrap();
    SynchronousOperations::write_sync(&fs, &mut file, b"data", 0).unwrap();
    BaseOperations::close(&fs, &mut file).unwrap();
    FileSystemOperations::rename(&fs, Path::new("/first"), Path::new("/renamed")).unwrap();
    assert_eq!(inode(&fs, "/renamed"), first);

    // A new mount does not give the inode of a removed entry again.
    let third = inode(&fs, "/third");
    FileSystemOperations::remove(&fs, Path::new("/third")).unwrap();
    drop(fs);
    let fs = FileSystem::new(device, options).unwrap();
    FileSystemOperations::create_file(&fs, Path::new("/fourth"), &Attributes::new()).unwrap();
    assert!(inode(&fs, "/fourth") > third);
}

#[test]
fn an_open_with_create_numbers_an_existing_file_without_an_inode() {
    let fs = initialize();
    let path = Path::new("/old");
    FileSystemOperations::create_file(&fs, path, &Attributes::new()).unwrap();
    // The attributes of a file from before the inodes.
    let stored = attributes_with_kind(Kind::File as u8);
    store_attributes(&fs, c"/old", &stored[..size_of::<InternalAttributes>()]);
    let inode = || {
        let mut attributes = Attributes::new().set_mask(AttributeFlags::Inode);
        FileSystemOperations::get_attributes(&fs, path, &mut attributes).unwrap();
        *attributes.get_inode().unwrap()
    };
    assert_eq!(inode(), 0);

    let flags = Flags::new(
        file_system::AccessFlags::Write,
        Some(CreateFlags::Create),
        None,
    );
    let mut file = Context::new_empty();
    fs.lookup_file(&mut file, path, flags).unwrap();
    BaseOperations::close(&fs, &mut file).unwrap();
    assert!(inode() > 1 << 32);
}

#[test]
fn directory_listing_falls_back_to_zero_when_attributes_are_missing() {
    let fs = initialize();
    fs.operation(|native| {
        let mut raw_file = littlefs::lfs_file_t::default();
        unsafe {
            convert_result(littlefs::lfs_file_open(
                native,
                &mut raw_file,
                c"/external-file".as_ptr(),
                constants::OPEN_CREATE | constants::OPEN_WRITE_ONLY,
            ))?;
            convert_result(littlefs::lfs_file_close(native, &mut raw_file))?;
            convert_result(littlefs::lfs_mkdir(native, c"/external-dir".as_ptr()))?;
        }
        Ok(())
    })
    .unwrap();

    let file_entry = find_entry(&fs, Path::ROOT, "external-file");
    assert_eq!(file_entry.inode, 0);
    assert_eq!(file_entry.kind, Kind::File);
    assert_eq!(file_entry.modification, file_system::Time::new(0));

    let dir_entry = find_entry(&fs, Path::ROOT, "external-dir");
    assert_eq!(dir_entry.inode, 0);
    assert_eq!(dir_entry.kind, Kind::Directory);
    assert_eq!(dir_entry.modification, file_system::Time::new(0));
}

#[test]
fn format_and_mount_reject_invalid_settings() {
    let device = MemoryDevice::<128>::new_static(128 * 16);
    let small_blocks = MemoryDevice::<112>::new_static(112 * 16);
    let one_block = MemoryDevice::<128>::new_static(128);
    let invalid = Err(io_error::Kind::InvalidArgument);

    for (device, options) in [
        (device as &dyn DirectBlockDevice, Options::new(0)),
        (device, Options::new(8)),
        (device, Options::new(48)),
        (device, Options::new(144)),
        (device, Options::new(16).set_block_cycles(0)),
        (small_blocks, Options::new(16)),
        (one_block, Options::new(16)),
    ] {
        assert_eq!(FileSystem::format(device, options), invalid);
        assert_eq!(FileSystem::new(device, options).map(drop), invalid);
    }

    for options in [
        Options::new(16),
        Options::new(16).set_block_cycles(1),
        Options::new(128).set_block_cycles(u16::MAX),
    ] {
        FileSystem::format(device, options).unwrap();
        FileSystem::new(device, options).unwrap();
    }
}

const MALFORMED_IMAGE: &[u8] = &[
    0x03, 0x00, 0x00, 0x00, 0xf0, 0x0f, 0xff, 0xf7, 0x6c, 0x69, 0x74, 0x74, 0x6c, 0x65, 0x66, 0x73,
    0x2f, 0xe0, 0x00, 0x10, 0x01, 0x00, 0x02, 0x00, 0x00, 0x02, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00,
    0xff, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0x7f, 0xfe, 0x03, 0x00, 0x00, 0x10, 0x00, 0x00, 0x28,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x30,
    0x00, 0x00, 0x04, 0x35, 0x73, 0x79, 0x73, 0x74, 0x65, 0x20, 0x00, 0x00, 0x05, 0x10, 0x00, 0x00,
    0x30, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    0x00, 0x50, 0x0f, 0xf8, 0x38, 0xa9, 0x57, 0x9c, 0x18, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xa4, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x94, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0xa0, 0x00, 0x03, 0xf7, 0x10, 0x00, 0x00,
    0x00, 0xaa, 0xb4, 0x44, 0x13, 0x0f, 0xe0, 0x00, 0x04, 0x61, 0x6f, 0xc9, 0x63, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0x90, 0x0f, 0xfc, 0x0c, 0x40, 0x00, 0x00, 0x03, 0x62, 0x6f, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// A malformed image whose root metadata pair holds a tag of the
/// in-memory-only "from" types (here a move). `lfs_dir_traverse` used to
/// reinterpret the 8-byte on-disk buffer of such a tag as a full `lfs_mdir_t`
/// and read past it, a stack-buffer-overflow under AddressSanitizer
/// (core#1281). The image still mounts, but a commit on the malformed
/// directory must fail with an error instead.
#[test]
fn malformed_image_with_on_disk_move_tag_fails_the_commit_with_an_error() {
    const DEVICE_SIZE: usize = 32 * 512;
    let device = MemoryDevice::<512>::new_static(DEVICE_SIZE);
    let mut image = alloc::vec![0xff; DEVICE_SIZE];
    image[..MALFORMED_IMAGE.len()].copy_from_slice(MALFORMED_IMAGE);
    file_system::DirectSynchronousOperations::write_sync(device, &image, 0).unwrap();

    let options = Options::new(CACHE_SIZE);
    let file_system = FileSystem::new(device, options).unwrap();

    // Walk the root directory like the fuzz harness does.
    let mut context = Context::new_empty();
    file_system
        .lookup_directory(&mut context, Path::ROOT)
        .unwrap();
    while let Some(entry) = DirectoryOperations::read(&file_system, &mut context).unwrap() {
        let _ = entry;
    }
    DirectoryOperations::close(&file_system, &mut context).unwrap();

    // A write on the malformed directory reports corruption, it does not read
    // past a stack buffer.
    assert_eq!(
        FileSystemOperations::create_file(&file_system, Path::new("/fuzz"), &Attributes::new()),
        Err(io_error::Kind::CorruptData)
    );
}

/// Store `attributes` as they are, without the checks of the file system.
fn store_attributes(fs: &FileSystem, path: &core::ffi::CStr, attributes: &[u8]) {
    fs.operation(|native| {
        convert_result(unsafe {
            littlefs::lfs_setattr(
                native,
                path.as_ptr(),
                InternalAttributes::IDENTIFIER,
                attributes.as_ptr().cast(),
                attributes.len() as u32,
            )
        })
        .map(drop)
    })
    .unwrap();
}

/// The stored form of the default attributes with the kind byte `kind`, with
/// room for a longer attribute.
fn attributes_with_kind(kind: u8) -> [u8; size_of::<InternalAttributes>() + 1] {
    let mut attributes = InternalAttributes::new();
    attributes.kind = kind;
    let mut bytes = [0; size_of::<InternalAttributes>() + 1];
    // SAFETY: the structure has no padding and the buffer is larger.
    unsafe {
        bytes
            .as_mut_ptr()
            .cast::<InternalAttributes>()
            .write_unaligned(attributes);
    }
    bytes
}

/// A card can hold attributes that Xila did not write (core#1342).
#[test]
fn invalid_stored_attributes_report_corrupt_data() {
    const SIZE: usize = size_of::<InternalAttributes>();
    let fs = initialize();
    let path = Path::new("/invalid");
    FileSystemOperations::create_file(&fs, path, &Attributes::new()).unwrap();

    for (kind, size) in [
        (0, SIZE),
        (8, SIZE),
        (u8::MAX, SIZE),
        // Too short: LittleFS fills the kind with zero.
        (Kind::File as u8, SIZE - 2),
        // Too long, and one byte short: the kind is valid.
        (Kind::File as u8, SIZE + 1),
        (Kind::File as u8, SIZE - 1),
        // The version zero.
        (Kind::File as u8, 0),
    ] {
        let mut stored = attributes_with_kind(kind);
        let size = if size == 0 {
            stored[SIZE - 1] = 0;
            SIZE
        } else {
            size
        };
        store_attributes(&fs, c"/invalid", &stored[..size]);
        let corrupt = Err(io_error::Kind::CorruptData);
        let case = (kind, size);

        for mask in [AttributeFlags::Kind, AttributeFlags::User] {
            let mut attributes = Attributes::new().set_mask(mask);
            assert_eq!(
                FileSystemOperations::get_attributes(&fs, path, &mut attributes),
                corrupt,
                "{case:?}"
            );
        }
        assert_eq!(
            FileSystemOperations::set_attributes(
                &fs,
                path,
                &Attributes::new().set_user(users::UserIdentifier::new(1))
            ),
            corrupt,
            "{case:?}"
        );

        let mut directory = Context::new_empty();
        fs.lookup_directory(&mut directory, Path::ROOT).unwrap();
        let listing = loop {
            match DirectoryOperations::read(&fs, &mut directory) {
                Ok(Some(_)) => {}
                result => break result.map(drop),
            }
        };
        assert_eq!(listing, corrupt, "{case:?}");
        DirectoryOperations::close(&fs, &mut directory).unwrap();
    }

    // An open file reads the attribute into its handle without its size. The
    // unknown kind must still be rejected when it is used.
    store_attributes(&fs, c"/invalid", &attributes_with_kind(0)[..SIZE]);
    let mut file = Context::new_empty();
    fs.lookup_file(&mut file, path, file_system::AccessFlags::Read.into())
        .unwrap();
    let mut attributes = Attributes::new().set_mask(AttributeFlags::Kind);
    assert_eq!(
        AttributeOperations::get_attributes(&fs, &mut file, &mut attributes),
        Err(io_error::Kind::CorruptData)
    );
    BaseOperations::close(&fs, &mut file).unwrap();
}

/// The format of the storage. A change breaks the volumes that exist.
#[test]
fn stored_attributes_have_version_1_and_little_endian_integers() {
    let fs = initialize();
    let path = Path::new("/golden");
    let attributes = Attributes::new()
        .set_inode(0x0102_0304_0506_0708)
        .set_creation(file_system::Time::new(2))
        .set_modification(file_system::Time::new(3))
        .set_access(file_system::Time::new(4))
        .set_status(file_system::Time::new(5))
        .set_user(users::UserIdentifier::new(0x0607))
        .set_group(users::GroupIdentifier::new(0x0809))
        .set_permissions(file_system::Permissions::from_octal(0o751).unwrap())
        .set_kind(Kind::File);
    FileSystemOperations::create_file(&fs, path, &attributes).unwrap();

    let mut expected = [0; 48];
    for (offset, value) in [
        (0, 0x0102_0304_0506_0708),
        (8, 2),
        (16, 3),
        (24, 4),
        (32, 5_u64),
    ] {
        expected[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let permissions = file_system::Permissions::from_octal(0o751).unwrap();
    expected[40..42].copy_from_slice(&0x0607_u16.to_le_bytes());
    expected[42..44].copy_from_slice(&0x0809_u16.to_le_bytes());
    expected[44..46].copy_from_slice(&permissions.as_u16().to_le_bytes());
    expected[46..].copy_from_slice(&[Kind::File as u8, 1]);
    assert_eq!(load_attributes(&fs, c"/golden"), (48, expected));
}

#[test]
fn a_longer_record_of_a_later_version_is_read_by_its_known_part() {
    let fs = initialize();
    let path = Path::new("/later");
    FileSystemOperations::create_file(&fs, path, &Attributes::new()).unwrap();
    let mut later = attributes_with_kind(Kind::File as u8);
    later[47] = 2;

    let user = Attributes::new().set_user(users::UserIdentifier::new(7));
    let read_user = || {
        let mut attributes = Attributes::new().set_mask(AttributeFlags::User);
        FileSystemOperations::get_attributes(&fs, path, &mut attributes).unwrap();
        attributes.get_user().copied()
    };

    // A change of the path writes the known part with the present version.
    store_attributes(&fs, c"/later", &later);
    assert_eq!(read_user(), Some(users::UserIdentifier::ROOT));
    FileSystemOperations::set_attributes(&fs, path, &user).unwrap();
    assert_eq!(read_user(), Some(users::UserIdentifier::new(7)));
    let (size, stored) = load_attributes(&fs, c"/later");
    assert_eq!((size, stored[47]), (48, 1));

    // A write through an open file does the same.
    store_attributes(&fs, c"/later", &later);
    fs.operation(|native| {
        let mut file = crate::File::lookup(native, path, file_system::AccessFlags::Write.into())?;
        file.write(native, b"data", 0)?;
        file.close(native)
    })
    .unwrap();
    let (size, stored) = load_attributes(&fs, c"/later");
    assert_eq!((size, stored[47]), (48, 1));
}

/// The stored size and the first 48 bytes of the attributes.
fn load_attributes(fs: &FileSystem, path: &core::ffi::CStr) -> (u32, [u8; 48]) {
    let mut bytes = [0; 48];
    let size = fs
        .operation(|native| {
            convert_result(unsafe {
                littlefs::lfs_getattr(
                    native,
                    path.as_ptr(),
                    InternalAttributes::IDENTIFIER,
                    bytes.as_mut_ptr().cast(),
                    48,
                )
            })
        })
        .unwrap();
    (size, bytes)
}

/// A card can hold names that are not UTF-8 (core#1342). They must not hide
/// the other entries.
#[test]
fn directory_listing_skips_names_that_are_not_utf_8() {
    let fs = initialize();
    fs.operation(|native| {
        for name in [c"/before", c"/b\xff", c"/c-after"] {
            convert_result(unsafe { littlefs::lfs_mkdir(native, name.as_ptr()) })?;
        }
        Ok(())
    })
    .unwrap();

    let mut directory = Context::new_empty();
    fs.lookup_directory(&mut directory, Path::ROOT).unwrap();
    let mut names = alloc::vec::Vec::new();
    while let Some(entry) = DirectoryOperations::read(&fs, &mut directory).unwrap() {
        names.push(entry.name);
    }
    DirectoryOperations::close(&fs, &mut directory).unwrap();

    assert_eq!(names, [".", "..", "before", "c-after"]);
}
