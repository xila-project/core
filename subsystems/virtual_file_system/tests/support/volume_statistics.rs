use super::*;
use file_system::{Permissions, VolumeStatistics};
use io_error::Kind;
use task::test;
use users::{GroupIdentifier, UserIdentifier};

/// A root volume of 1024 blocks and a second volume of 256 blocks at `/card`.
async fn fixture() -> (TaskIdentifier, &'static VirtualFileSystem) {
    let (task, virtual_file_system) = initialize().await;
    let card = MemoryDevice::<512>::new_static(256 * 512);
    let card = little_fs::FileSystem::new_format(card, little_fs::Options::new(256)).unwrap();
    virtual_file_system
        .mount_file_system(card, &"/card", task)
        .await
        .unwrap();
    virtual_file_system
        .mount_file_system(memory_file_system::FileSystem::new(), &"/memory", task)
        .await
        .unwrap();
    (task, virtual_file_system)
}

async fn read(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &str,
) -> io_error::Result<VolumeStatistics> {
    virtual_file_system.get_volume_statistics(task, &path).await
}

#[test]
async fn each_path_reports_its_own_volume() {
    let (task, vfs) = fixture().await;
    File::write_to_path(vfs, task, "/card/file", &[7; 2000])
        .await
        .unwrap();

    let root = read(vfs, task, "/").await.unwrap();
    assert_eq!((root.block_size, root.block_count), (512, 1024));
    assert_eq!(root.size(), 1024 * 512);

    let card = read(vfs, task, "/card").await.unwrap();
    assert_eq!((card.block_size, card.block_count), (512, 256));
    assert!(card.free_size() + 2000 < card.size());
    assert_eq!(read(vfs, task, "/card/file").await, Ok(card));

    // A symbolic link reports the volume of its target.
    vfs.create_symlink(task, Path::from_str("/card"), Path::from_str("/link"))
        .await
        .unwrap();
    assert_eq!(read(vfs, task, "/link").await, Ok(card));

    let mut file = File::open(vfs, task, "/card/file", AccessFlags::Write.into())
        .await
        .unwrap();
    assert_eq!(file.get_volume_statistics().await, Ok(card));

    assert_eq!(read(vfs, task, "/missing").await, Err(Kind::NotFound));
}

#[test]
async fn a_volume_without_a_size_reports_an_error() {
    let (task, vfs) = fixture().await;
    assert_eq!(read(vfs, task, "/memory").await, Err(Kind::Unsupported));

    let (mut reader, _writer) = File::create_unnamed_pipe(vfs, 512, StateFlags::empty())
        .await
        .unwrap();
    assert_eq!(reader.get_volume_statistics().await, Err(Kind::Unsupported));
}

#[test]
async fn a_guest_reads_only_the_volumes_beneath_its_root() {
    let (task, vfs) = fixture().await;
    let card = read(vfs, task, "/card").await.unwrap();
    let root = Path::from_str("/card");
    let beneath = async |path: &str| vfs.get_volume_statistics_beneath(task, &path, root).await;
    assert_eq!(beneath("").await, Ok(card));
    assert_eq!(beneath("..").await, Err(Kind::PathEscapesRoot));
    assert_eq!(beneath("/").await, Err(Kind::PathEscapesRoot));

    let directory = vfs.pin_directory(task, root).await.unwrap();
    assert_eq!(
        directory
            .get_volume_statistics(task, Path::from_str(""))
            .await,
        Ok(card)
    );
}

#[test]
async fn a_search_permission_on_the_path_is_necessary_and_sufficient() {
    let (task, vfs) = fixture().await;
    vfs.create_directory(task, &"/private").await.unwrap();
    File::write_to_path(vfs, task, "/private/file", b"data")
        .await
        .unwrap();
    let mode = async |path: &str, mode: u16| {
        vfs.set_permissions(task, path, Permissions::from_octal(mode).unwrap())
            .await
            .unwrap()
    };
    mode("/", 0o755).await;
    mode("/private", 0o711).await;
    mode("/private/file", 0o600).await;

    let user = UserIdentifier::new(1001);
    let group = GroupIdentifier::new(3000);
    vfs.users_manager().add_group(group, "users", &[]).unwrap();
    vfs.users_manager()
        .add_user(user, "user", group, "/")
        .unwrap();
    vfs.task_manager().set_user(task, user).unwrap();
    assert!(read(vfs, task, "/private/file").await.is_ok());

    vfs.task_manager()
        .set_user(task, UserIdentifier::ROOT)
        .unwrap();
    mode("/private", 0o700).await;
    vfs.task_manager().set_user(task, user).unwrap();
    assert!(read(vfs, task, "/private").await.is_ok());
    assert_eq!(
        read(vfs, task, "/private/file").await,
        Err(Kind::PermissionDenied)
    );
}
