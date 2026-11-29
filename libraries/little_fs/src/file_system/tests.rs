extern crate std;

use file_system::{AttributeFlags, MemoryDevice, PartitionDevice};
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
    BaseOperations::flush_sync(&fs, &mut first).unwrap();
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
    BaseOperations::flush_sync(&fs, &mut stale).unwrap();
    BaseOperations::write_sync(&fs, &mut writer, b"payload", 0).unwrap();
    BaseOperations::flush_sync(&fs, &mut writer).unwrap();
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
        BaseOperations::read_sync(&fs, &mut check, &mut bytes, 0).unwrap(),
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
        BaseOperations::read_sync(&file_system, &mut context, &mut actual, 0).unwrap(),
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
        BaseOperations::write_sync(&fs, &mut file, payload, 0).unwrap(),
        payload.len()
    );
    BaseOperations::flush_sync(&fs, &mut file).unwrap();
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
