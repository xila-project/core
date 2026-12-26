use super::*;
use alloc::{string::String, vec::Vec};
use file_system::AccessFlags;
use file_system::SynchronousOperations;
use testing_support::file_system_tests::{
    FileSystemTestCapabilities, test_attribute_operations_with_capabilities,
    test_directory_attributes, test_directory_entry_metadata, test_directory_operations,
    test_directory_position_operations, test_directory_read_operations, test_directory_rewind,
    test_empty_directory_read, test_error_handling, test_file_creation_edge_cases,
    test_file_system_consistency, test_invalid_paths, test_long_filenames, test_nested_directories,
    test_rename_edge_cases, test_root_directory_operations, test_special_characters_in_names,
};
use users::{GroupIdentifier, UserIdentifier};

fn test_attribute_capabilities() -> FileSystemTestCapabilities {
    FileSystemTestCapabilities {
        readable: SUPPORTED_ATTRIBUTE_FLAGS | AttributeFlags::Size,
        writable: SUPPORTED_ATTRIBUTE_FLAGS,
    }
}

#[test]
fn shared_conformance_directory_operations() {
    let file_system = FileSystem::new();
    test_directory_operations(&file_system);
}

#[test]
fn shared_conformance_nested_directories() {
    let file_system = FileSystem::new();
    test_nested_directories(&file_system);
}

#[test]
fn shared_conformance_file_creation_edge_cases() {
    let file_system = FileSystem::new();
    test_file_creation_edge_cases(&file_system);
}

#[test]
fn shared_conformance_rename_edge_cases() {
    let file_system = FileSystem::new();
    test_rename_edge_cases(&file_system);
}

#[test]
fn shared_conformance_attribute_operations() {
    let file_system = FileSystem::new();
    test_attribute_operations_with_capabilities(&file_system, test_attribute_capabilities());
}

#[test]
fn shared_conformance_directory_attributes() {
    let file_system = FileSystem::new();
    test_directory_attributes(&file_system);
}

#[test]
fn shared_conformance_error_handling() {
    let file_system = FileSystem::new();
    test_error_handling(&file_system);
}

#[test]
fn shared_conformance_invalid_paths() {
    let file_system = FileSystem::new();
    test_invalid_paths(&file_system);
}

#[test]
fn shared_conformance_file_system_consistency() {
    let file_system = FileSystem::new();
    test_file_system_consistency(&file_system);
}

#[test]
fn shared_conformance_directory_read_operations() {
    let file_system = FileSystem::new();
    test_directory_read_operations(&file_system);
}

#[test]
fn shared_conformance_directory_position_operations() {
    let file_system = FileSystem::new();
    test_directory_position_operations(&file_system);
}

#[test]
fn shared_conformance_directory_rewind() {
    let file_system = FileSystem::new();
    test_directory_rewind(&file_system);
}

#[test]
fn shared_conformance_empty_directory_read() {
    let file_system = FileSystem::new();
    test_empty_directory_read(&file_system);
}

#[test]
fn shared_conformance_directory_entry_metadata() {
    let file_system = FileSystem::new();
    test_directory_entry_metadata(&file_system);
}

#[test]
fn shared_conformance_root_directory_operations() {
    let file_system = FileSystem::new();
    test_root_directory_operations(&file_system);
}

#[test]
fn shared_conformance_long_filenames() {
    let file_system = FileSystem::new();
    test_long_filenames(&file_system);
}

#[test]
fn shared_conformance_special_characters_in_names() {
    let file_system = FileSystem::new();
    test_special_characters_in_names(&file_system);
}

#[test]
fn node_memory_footprint_is_compact() {
    #[cfg(target_pointer_width = "32")]
    assert_eq!(core::mem::size_of::<Node>(), 64);
    #[cfg(target_pointer_width = "64")]
    assert_eq!(core::mem::size_of::<Node>(), 72);

    assert_eq!(
        core::mem::size_of::<Option<Node>>(),
        core::mem::size_of::<Node>()
    );
}

#[test]
fn lookup_file_and_content_operations_return_unsupported_operation() {
    let file_system = FileSystem::new();
    let node_path = Path::new("/serial0");
    file_system
        .create_file(node_path, &Attributes::new())
        .unwrap();

    let mut context = Context::new_empty();
    assert_eq!(
        file_system.lookup_file(&mut context, node_path, AccessFlags::Read.into()),
        Err(io_error::Kind::Unsupported)
    );
    assert_eq!(
        file_system.lookup_file(&mut context, Path::ROOT, AccessFlags::Read.into()),
        Err(io_error::Kind::IsADirectory)
    );
    assert_eq!(
        file_system.lookup_file(
            &mut context,
            Path::new("/missing"),
            AccessFlags::Read.into()
        ),
        Err(io_error::Kind::NotFound)
    );

    let mut buffer = [0u8; 8];
    assert_eq!(
        SynchronousOperations::read_sync(&file_system, &mut context, &mut buffer, 0),
        Err(io_error::Kind::Unsupported)
    );
    assert_eq!(
        SynchronousOperations::write_sync(&file_system, &mut context, b"data", 0),
        Err(io_error::Kind::Unsupported)
    );
    assert_eq!(
        SynchronousOperations::flush_sync(&file_system, &mut context),
        Err(io_error::Kind::Unsupported)
    );
    assert_eq!(
        BaseOperations::set_position(&file_system, &mut context, 0, &Position::Start(0)),
        Err(io_error::Kind::Unsupported)
    );
    assert_eq!(
        BaseOperations::open(&file_system, &mut context),
        Err(io_error::Kind::Unsupported)
    );
    assert_eq!(
        BaseOperations::close(&file_system, &mut context),
        Err(io_error::Kind::Unsupported)
    );
}

#[test]
fn device_and_pipe_attributes_round_trip_and_links_remain_unsupported() {
    let file_system = FileSystem::new();
    assert_eq!(file_system.writable_attributes(), SUPPORTED_ATTRIBUTE_FLAGS);
    assert_eq!(file_system.persistent_attributes(), AttributeFlags::empty());

    let node_path = Path::new("/tty0");
    file_system
        .create_file(node_path, &Attributes::new())
        .unwrap();

    let updated = Attributes::new()
        .set_kind(Kind::CharacterDevice)
        .set_inode(7)
        .set_user(UserIdentifier::new(1000))
        .set_group(GroupIdentifier::new(100))
        .set_permissions(Permissions::DEVICE_DEFAULT);
    FileSystemOperations::set_attributes(&file_system, node_path, &updated).unwrap();

    let mut actual = Attributes::new().set_mask(AttributeFlags::all());
    FileSystemOperations::get_attributes(&file_system, node_path, &mut actual).unwrap();
    assert_eq!(actual.get_mask(), SUPPORTED_ATTRIBUTE_FLAGS);
    assert_eq!(actual.get_kind(), Some(&Kind::CharacterDevice));
    assert_eq!(actual.get_inode(), Some(&7));
    assert_eq!(actual.get_user(), Some(&UserIdentifier::new(1000)));
    assert_eq!(actual.get_group(), Some(&GroupIdentifier::new(100)));
    assert_eq!(actual.get_permissions(), Some(&Permissions::DEVICE_DEFAULT));
    assert_eq!(actual.get_size(), None);
    assert_eq!(actual.get_links(), None);

    assert_eq!(
        file_system.create_symlink(
            Path::new("/tty0"),
            Path::new("/tty_link"),
            &Attributes::new()
        ),
        Err(io_error::Kind::Unsupported)
    );
    assert_eq!(
        file_system.link(Path::new("/tty0"), Path::new("/tty_hardlink")),
        Err(io_error::Kind::Unsupported)
    );
    let mut symlink_buffer = [0u8; 16];
    assert_eq!(
        file_system.read_symlink(Path::new("/tty_link"), &mut symlink_buffer),
        Err(io_error::Kind::Unsupported)
    );
}

#[test]
fn rename_and_move_semantics_match_little_fs() {
    let file_system = FileSystem::new();
    file_system
        .create_directory(Path::new("/uart"), &Attributes::new())
        .unwrap();
    file_system
        .create_directory(Path::new("/serial"), &Attributes::new())
        .unwrap();
    file_system
        .create_file(Path::new("/uart/uart0"), &Attributes::new())
        .unwrap();
    file_system
        .create_file(Path::new("/uart/uart1"), &Attributes::new())
        .unwrap();

    let uart0_attributes = Attributes::new()
        .set_kind(Kind::CharacterDevice)
        .set_inode(11);
    FileSystemOperations::set_attributes(&file_system, Path::new("/uart/uart0"), &uart0_attributes)
        .unwrap();

    // Rename within the same directory.
    file_system
        .rename(Path::new("/uart/uart0"), Path::new("/uart/console"))
        .unwrap();

    let mut read_back = Attributes::new().set_mask(AttributeFlags::Kind | AttributeFlags::Inode);
    assert_eq!(
        FileSystemOperations::get_attributes(
            &file_system,
            Path::new("/uart/uart0"),
            &mut read_back
        ),
        Err(io_error::Kind::NotFound)
    );
    FileSystemOperations::get_attributes(&file_system, Path::new("/uart/console"), &mut read_back)
        .unwrap();
    assert_eq!(read_back.get_kind(), Some(&Kind::CharacterDevice));
    assert_eq!(read_back.get_inode(), Some(&11));

    // Move across directories and overwrite existing target file.
    file_system
        .create_file(Path::new("/serial/console"), &Attributes::new())
        .unwrap();
    file_system
        .rename(Path::new("/uart/console"), Path::new("/serial/console"))
        .unwrap();
    FileSystemOperations::get_attributes(
        &file_system,
        Path::new("/serial/console"),
        &mut read_back,
    )
    .unwrap();
    assert_eq!(read_back.get_inode(), Some(&11));

    // Moving a directory beneath itself is rejected.
    file_system
        .create_directory(Path::new("/uart/child"), &Attributes::new())
        .unwrap();
    assert_eq!(
        file_system.rename(Path::new("/uart"), Path::new("/uart/child/nested")),
        Err(io_error::Kind::InvalidArgument)
    );

    // Type mismatch and non-empty directory overwrite errors.
    assert_eq!(
        file_system.rename(Path::new("/serial/console"), Path::new("/uart")),
        Err(io_error::Kind::IsADirectory)
    );
    assert_eq!(
        file_system.rename(Path::new("/uart"), Path::new("/serial/console")),
        Err(io_error::Kind::NotADirectory)
    );
    assert_eq!(
        file_system.rename(Path::new("/serial"), Path::new("/uart")),
        Err(io_error::Kind::DirectoryNotEmpty)
    );
}

#[test]
fn directory_listing_includes_dot_and_dot_dot_and_attribute_context() {
    let file_system = FileSystem::new();
    file_system
        .create_directory(Path::new("/uart"), &Attributes::new())
        .unwrap();
    file_system
        .create_file(Path::new("/uart/uart0"), &Attributes::new())
        .unwrap();

    let mut root_context = Context::new_empty();
    file_system
        .lookup_directory(&mut root_context, Path::ROOT)
        .unwrap();

    let mut root_names = Vec::new();
    while let Some(entry) = DirectoryOperations::read(&file_system, &mut root_context).unwrap() {
        root_names.push(entry.name);
    }
    assert_eq!(
        root_names,
        Vec::from([String::from("."), String::from(".."), String::from("uart")])
    );

    let mut directory_attributes = Attributes::new().set_mask(AttributeFlags::Kind);
    AttributeOperations::get_attributes(&file_system, &mut root_context, &mut directory_attributes)
        .unwrap();
    assert_eq!(directory_attributes.get_kind(), Some(&Kind::Directory));

    let mut cloned_context = BaseOperations::clone_context(&file_system, &root_context).unwrap();
    DirectoryOperations::close(&file_system, &mut root_context).unwrap();
    DirectoryOperations::rewind(&file_system, &mut cloned_context).unwrap();
    assert_eq!(
        DirectoryOperations::read(&file_system, &mut cloned_context)
            .unwrap()
            .unwrap()
            .name,
        "."
    );
    DirectoryOperations::close(&file_system, &mut cloned_context).unwrap();
}

#[test]
fn unmount_clears_state_and_mount_reinitializes() {
    let file_system = FileSystem::new();
    file_system
        .create_file(Path::new("/temporary_node"), &Attributes::new())
        .unwrap();

    file_system.mount().unwrap();
    let mut attributes = Attributes::new().set_mask(AttributeFlags::Kind);
    FileSystemOperations::get_attributes(
        &file_system,
        Path::new("/temporary_node"),
        &mut attributes,
    )
    .unwrap();

    file_system.unmount().unwrap();
    assert_eq!(
        file_system.create_file(Path::new("/after_unmount"), &Attributes::new()),
        Err(io_error::Kind::DeviceUnavailable)
    );
    assert_eq!(
        file_system.unmount(),
        Err(io_error::Kind::DeviceUnavailable)
    );

    file_system.mount().unwrap();
    assert_eq!(
        FileSystemOperations::get_attributes(
            &file_system,
            Path::new("/temporary_node"),
            &mut attributes,
        ),
        Err(io_error::Kind::NotFound)
    );
}

#[test]
fn directory_position_and_stale_generation_after_remove() {
    let file_system = FileSystem::new();
    file_system
        .create_directory(Path::new("/devices"), &Attributes::new())
        .unwrap();
    file_system
        .create_file(Path::new("/devices/first"), &Attributes::new())
        .unwrap();
    file_system
        .create_file(Path::new("/devices/second"), &Attributes::new())
        .unwrap();

    let mut context = Context::new_empty();
    file_system
        .lookup_directory(&mut context, Path::new("/devices"))
        .unwrap();

    assert_eq!(
        DirectoryOperations::read(&file_system, &mut context)
            .unwrap()
            .unwrap()
            .name,
        "."
    );
    let after_dot = DirectoryOperations::get_position(&file_system, &mut context).unwrap();
    assert_eq!(
        DirectoryOperations::read(&file_system, &mut context)
            .unwrap()
            .unwrap()
            .name,
        ".."
    );
    assert_eq!(
        DirectoryOperations::read(&file_system, &mut context)
            .unwrap()
            .unwrap()
            .name,
        "first"
    );
    file_system.remove(Path::new("/devices/second")).unwrap();
    assert_eq!(
        DirectoryOperations::read(&file_system, &mut context).unwrap(),
        None
    );

    DirectoryOperations::set_position(&file_system, &mut context, after_dot).unwrap();
    assert_eq!(
        DirectoryOperations::read(&file_system, &mut context)
            .unwrap()
            .unwrap()
            .name,
        ".."
    );
    DirectoryOperations::close(&file_system, &mut context).unwrap();

    // Removing a non-empty directory fails.
    assert_eq!(
        file_system.remove(Path::new("/devices")),
        Err(io_error::Kind::DirectoryNotEmpty)
    );

    // Removing an empty directory invalidates open handles even if its slot is reused.
    file_system
        .create_directory(Path::new("/transient"), &Attributes::new())
        .unwrap();
    let mut stale_context = Context::new_empty();
    file_system
        .lookup_directory(&mut stale_context, Path::new("/transient"))
        .unwrap();
    file_system.remove(Path::new("/transient")).unwrap();
    file_system
        .create_directory(Path::new("/reused"), &Attributes::new())
        .unwrap();
    assert_eq!(
        DirectoryOperations::read(&file_system, &mut stale_context),
        Err(io_error::Kind::NotFound)
    );
}

#[test]
fn set_attributes_validates_kind_transitions_and_path_errors() {
    let file_system = FileSystem::new();
    file_system
        .create_directory(Path::new("/folder"), &Attributes::new())
        .unwrap();
    file_system
        .create_file(Path::new("/folder/node"), &Attributes::new())
        .unwrap();

    let mut attributes = Attributes::new().set_kind(Kind::File);
    assert_eq!(
        FileSystemOperations::set_attributes(&file_system, Path::new("/folder"), &attributes),
        Err(io_error::Kind::IsADirectory)
    );

    attributes = Attributes::new().set_kind(Kind::Directory);
    assert_eq!(
        FileSystemOperations::set_attributes(&file_system, Path::new("/folder/node"), &attributes),
        Err(io_error::Kind::InvalidArgument)
    );

    attributes = Attributes::new().set_kind(Kind::Pipe).set_inode(5);
    FileSystemOperations::set_attributes(&file_system, Path::new("/folder/node"), &attributes)
        .unwrap();

    let mut read_back = Attributes::new().set_mask(AttributeFlags::Kind | AttributeFlags::Inode);
    FileSystemOperations::get_attributes(
        &file_system,
        Path::new("/folder/./../folder/node"),
        &mut read_back,
    )
    .unwrap();
    assert_eq!(read_back.get_kind(), Some(&Kind::Pipe));
    assert_eq!(read_back.get_inode(), Some(&5));

    assert_eq!(
        FileSystemOperations::get_attributes(
            &file_system,
            Path::new("/folder/node/"),
            &mut read_back,
        ),
        Err(io_error::Kind::NotADirectory)
    );
    assert_eq!(
        file_system.create_file(Path::new("/missing/node"), &Attributes::new()),
        Err(io_error::Kind::NotFound)
    );
    assert_eq!(
        file_system.create_file(Path::new("/folder/node/child"), &Attributes::new()),
        Err(io_error::Kind::NotADirectory)
    );
    // An empty path is the root, as for a mount point's own directory.
    assert_eq!(
        file_system.create_file(Path::EMPTY, &Attributes::new()),
        Err(io_error::Kind::IsADirectory)
    );
    assert_eq!(
        file_system.create_directory(Path::EMPTY, &Attributes::new()),
        Err(io_error::Kind::AlreadyExists)
    );
    assert_eq!(
        file_system.create_file(Path::new("/bad\0name"), &Attributes::new()),
        Err(io_error::Kind::InvalidArgument)
    );
}

#[test]
fn directory_entries_carry_inode_and_modification_time() {
    let file_system = FileSystem::new();
    let root_mtime = file_system::Time::new(1_700_000_000);
    let dir_mtime = file_system::Time::new(1_700_000_100);
    let file_mtime = file_system::Time::new(1_700_000_200);

    FileSystemOperations::set_attributes(
        &file_system,
        Path::ROOT,
        &Attributes::new().set_inode(1).set_modification(root_mtime),
    )
    .unwrap();
    file_system
        .create_directory(Path::new("/dir"), &Attributes::new())
        .unwrap();
    FileSystemOperations::set_attributes(
        &file_system,
        Path::new("/dir"),
        &Attributes::new().set_inode(2).set_modification(dir_mtime),
    )
    .unwrap();
    file_system
        .create_file(Path::new("/dir/item"), &Attributes::new())
        .unwrap();
    FileSystemOperations::set_attributes(
        &file_system,
        Path::new("/dir/item"),
        &Attributes::new().set_inode(3).set_modification(file_mtime),
    )
    .unwrap();

    let mut context = Context::new_empty();
    file_system
        .lookup_directory(&mut context, Path::new("/dir"))
        .unwrap();
    let mut entries = alloc::vec::Vec::new();
    while let Some(entry) = DirectoryOperations::read(&file_system, &mut context).unwrap() {
        entries.push(entry);
    }
    DirectoryOperations::close(&file_system, &mut context).unwrap();

    let dot = entries.iter().find(|entry| entry.name == ".").unwrap();
    assert_eq!(dot.inode, 2);
    assert_eq!(dot.modification, dir_mtime);

    let dot_dot = entries.iter().find(|entry| entry.name == "..").unwrap();
    assert_eq!(dot_dot.inode, 1);
    assert_eq!(dot_dot.modification, root_mtime);

    let item = entries.iter().find(|entry| entry.name == "item").unwrap();
    assert_eq!(item.inode, 3);
    assert_eq!(item.modification, file_mtime);
}
