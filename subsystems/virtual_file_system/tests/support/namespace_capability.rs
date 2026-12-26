//! Lookups through [`DirectoryCapability::namespace`], the root of a trusted program.
use super::*;
use file_system::Permissions;
use io_error::Kind;
use task::test;
use virtual_file_system::DirectoryCapability;

const READ: AccessFlags = AccessFlags::Read;

/// A volume at `/card` with the file `file`, and links in the root volume.
async fn fixture() -> (
    TaskIdentifier,
    &'static VirtualFileSystem,
    DirectoryCapability<'static>,
) {
    let (task, vfs) = initialize().await;
    mount_test_filesystem(vfs, task, "/card").await;
    vfs.create_directory(task, &"/work").await.unwrap();
    File::write_to_path(vfs, task, "/card/file", b"card")
        .await
        .unwrap();
    vfs.create_symlink(task, Path::new("/card/file"), Path::new("/work/link"))
        .await
        .unwrap();
    (task, vfs, DirectoryCapability::namespace(vfs))
}

async fn open(
    root: &DirectoryCapability<'_>,
    task: TaskIdentifier,
    path: &str,
) -> Result<(), Kind> {
    let mut file = root
        .open_file(task, Path::new(path), READ.into(), true)
        .await?;
    let mut contents = [0; 4];
    file.read(&mut contents).await?;
    assert_eq!(&contents, b"card");
    Ok(())
}

#[test]
async fn namespace_root_reaches_each_path_of_the_shell() {
    let (task, vfs, root) = fixture().await;
    for path in [
        "card/file",
        // The parent of the root is the root.
        "../card/file",
        "work/../../card/file",
        "work/link",
    ] {
        assert_eq!(open(&root, task, path).await, Ok(()), "{path}");
    }
    // An open directory stays confined, also if it is the same directory.
    let pinned = vfs.pin_directory(task, Path::ROOT).await.unwrap();
    let child = root
        .pin_directory(task, Path::new("work"), true)
        .await
        .unwrap();
    for (directory, path) in [
        (&pinned, "../card/file"),
        (&pinned, "work/link"),
        (&child, "../card/file"),
        (&child, "link"),
    ] {
        assert_eq!(
            open(directory, task, path).await,
            Err(Kind::PathEscapesRoot),
            "{path}"
        );
    }
}

#[test]
async fn namespace_root_reports_the_errors_of_a_directory() {
    let (task, vfs, root) = fixture().await;
    // The software development kit then opens the directory as a directory.
    assert_eq!(open(&root, task, "work").await, Err(Kind::IsADirectory));
    assert_eq!(open(&root, task, "card").await, Err(Kind::IsADirectory));
    assert_eq!(open(&root, task, "absent").await, Err(Kind::NotFound));
    // The other lookups give the same error.
    let result = vfs.open(&"/work", READ.into(), task).await;
    assert_eq!(result.err(), Some(Kind::IsADirectory));
    let result = vfs
        .open_beneath_with_lookup(&"work", READ.into(), task, Path::ROOT, true)
        .await;
    assert_eq!(result.err(), Some(Kind::IsADirectory));
    assert_eq!(
        open(&root, task, "/card/file").await,
        Err(Kind::PathEscapesRoot)
    );
    for path in ["", "work", "work/", "card"] {
        root.open_directory(task, Path::new(path)).await.unwrap();
    }
    root.create_directory(task, Path::new("card/new"))
        .await
        .unwrap();
    let path = Path::new("card/new");
    let statistics = root.get_statistics(task, path, true).await.unwrap();
    assert_eq!(statistics.kind, file_system::Kind::Directory);
    root.remove(task, path, RemovalMode::Directory)
        .await
        .unwrap();
    let result = root.get_statistics(task, path, true).await;
    assert_eq!(result.err(), Some(Kind::NotFound));
}

#[test]
async fn namespace_root_opens_an_executable_through_a_link() {
    let (task, vfs, root) = fixture().await;
    let (mut file, statistics) = root
        .open_executable(task, Path::new("work/link"))
        .await
        .unwrap();
    let mut contents = [0; 4];
    file.read(&mut contents).await.unwrap();
    assert_eq!(&contents, b"card");
    // The statistics are those of the target on the other volume.
    let target = vfs.get_statistics(&"/card/file").await.unwrap();
    assert_eq!(statistics.kind, file_system::Kind::File);
    assert_eq!(statistics.mount, target.mount);
    assert_eq!(statistics.size, target.size);
}

#[test]
async fn namespace_root_of_another_file_system_is_refused() {
    let (task, _, root) = fixture().await;
    let (_, _, other) = fixture().await;
    let file = Path::new("card/file");
    assert_eq!(
        root.rename(task, file, &other, Path::new("card/renamed"))
            .await,
        Err(Kind::InvalidArgument)
    );
    assert_eq!(open(&root, task, "card/file").await, Ok(()));
}

#[test]
async fn namespace_root_protects_mounts() {
    let (task, vfs, root) = fixture().await;
    let card = Path::new("card");
    assert_eq!(
        root.remove(task, card, RemovalMode::Any).await,
        Err(Kind::ResourceBusy)
    );
    assert_eq!(
        root.rename(task, card, &root, Path::new("other")).await,
        Err(Kind::ResourceBusy)
    );
    let file = Path::new("card/file");
    assert_eq!(
        root.rename(task, file, &root, Path::new("file")).await,
        Err(Kind::CrossDevice)
    );
    // The two capabilities of a rename can be of different types.
    let pinned = vfs.pin_directory(task, Path::new("/card")).await.unwrap();
    root.rename(task, file, &pinned, Path::new("renamed"))
        .await
        .unwrap();
    assert_eq!(open(&pinned, task, "renamed").await, Ok(()));
    pinned
        .rename(task, Path::new("renamed"), &root, file)
        .await
        .unwrap();
    assert_eq!(open(&root, task, "card/file").await, Ok(()));
}

#[test]
async fn namespace_root_applies_the_permissions_of_the_user() {
    let (task, vfs, root) = fixture().await;
    let user = unprivileged_user(vfs).await;
    vfs.set_permissions(task, "/work", Permissions::USER_FULL)
        .await
        .unwrap();
    vfs.task_manager().set_user(task, user).unwrap();
    assert_eq!(
        open(&root, task, "work/link").await,
        Err(Kind::PermissionDenied)
    );
    // The kind is known before the check of the directory itself.
    assert_eq!(open(&root, task, "work").await, Err(Kind::IsADirectory));
    assert_eq!(
        root.create_directory(task, Path::new("new")).await,
        Err(Kind::PermissionDenied)
    );
}
