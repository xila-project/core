//! `File::save`: the rights, the attributes and the state after a power cut.

use super::power_loss::{device_with_attribute_less_file, formatted_device, spawn, spawn_at};
use super::*;
use file_system::{MAXIMUM_SAVE_SIZE, Permissions, Special, Time};
use io_error::{Kind, Result};
use testing_support::{PowerCutDevice, check_each_power_cut};
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::SaveMode::{self, CreateNew, Replace};

const OWNER: UserIdentifier = UserIdentifier::new(1000);
const MEMBER: UserIdentifier = UserIdentifier::new(1001);
const GROUP: GroupIdentifier = GroupIdentifier::new(1000);
const RECORD: Permissions = Permissions::USER_READ_WRITE;
const SHARED: Permissions = Permissions::FILE_DEFAULT;

struct Fixture {
    task: TaskIdentifier,
    files: &'static VirtualFileSystem,
}

impl Fixture {
    /// The directory `/shared` belongs to `OWNER`. `MEMBER` can write in it.
    async fn new() -> Self {
        Self::on(formatted_device()).await
    }

    async fn on(device: &'static PowerCutDevice) -> Self {
        let (task, files, _) = spawn(device).await;
        let users = files.users_manager();
        users.add_group(GROUP, "shared", &[MEMBER]).unwrap();
        users
            .add_user(OWNER, "owner", GROUP, "/users/owner")
            .unwrap();
        let root = GroupIdentifier::ROOT;
        users
            .add_user(MEMBER, "member", root, "/users/member")
            .unwrap();
        files
            .set_permissions(task, "/", Permissions::DIRECTORY_DEFAULT)
            .await
            .unwrap();
        files.create_directory(task, &"/shared").await.unwrap();
        files
            .set_ownership(task, "/shared", Some(OWNER), Some(GROUP))
            .await
            .unwrap();
        Self { task, files }
    }

    async fn save_as(
        &self,
        user: UserIdentifier,
        path: &str,
        contents: &[u8],
        permissions: Permissions,
        mode: SaveMode,
    ) -> Result<()> {
        let tasks = self.files.task_manager();
        tasks.set_user(self.task, user).unwrap();
        let result = File::save(self.files, self.task, &path, contents, permissions, mode).await;
        tasks.set_user(self.task, UserIdentifier::ROOT).unwrap();
        result
    }

    async fn read(&self, path: &str) -> Vec<u8> {
        let mut contents = Vec::new();
        File::read_from_path(self.files, self.task, path, &mut contents)
            .await
            .unwrap();
        contents
    }

    async fn statistics(&self, path: &str) -> file_system::Statistics {
        self.files.get_statistics(&path).await.unwrap()
    }
}

#[task::test]
async fn save_creates_and_replaces_a_file() {
    let fixture = Fixture::new().await;
    let path = "/shared/record";
    fixture
        .save_as(OWNER, path, b"first", RECORD, CreateNew)
        .await
        .unwrap();
    let first = fixture.statistics(path).await;
    assert_eq!((first.user, first.group), (OWNER, GROUP));
    assert_eq!(first.permissions, RECORD);
    assert_eq!(first.creation, Time::new(1_000));
    assert_eq!(fixture.read(path).await, b"first");

    assert_eq!(
        fixture
            .save_as(OWNER, path, b"other", RECORD, CreateNew)
            .await,
        Err(Kind::AlreadyExists)
    );
    let large = vec![7; MAXIMUM_SAVE_SIZE];
    fixture
        .save_as(UserIdentifier::ROOT, path, &large, SHARED, Replace)
        .await
        .unwrap();
    let second = fixture.statistics(path).await;
    assert_eq!((second.user, second.group), (OWNER, GROUP));
    assert_eq!(second.permissions, SHARED);
    assert_eq!(
        (second.creation, second.inode),
        (first.creation, first.inode)
    );
    assert_eq!(fixture.read(path).await, large);

    let too_large = vec![7; MAXIMUM_SAVE_SIZE + 1];
    assert_eq!(
        fixture
            .save_as(OWNER, path, &too_large, SHARED, Replace)
            .await,
        Err(Kind::FileTooLarge)
    );
    assert_eq!(fixture.read(path).await, large);
}

#[task::test]
async fn save_needs_the_rights_of_an_open_that_creates_and_truncates() {
    let fixture = Fixture::new().await;
    let path = "/shared/record";
    // A new file: the write right on the directory.
    for mode in [Replace, CreateNew] {
        assert_eq!(
            fixture.save_as(OWNER, "/record", b"", RECORD, mode).await,
            Err(Kind::PermissionDenied)
        );
    }
    fixture
        .save_as(OWNER, path, b"owner", RECORD, Replace)
        .await
        .unwrap();
    // A replacement: the write right on the file, not on the directory.
    assert_eq!(
        fixture
            .save_as(MEMBER, path, b"member", RECORD, Replace)
            .await,
        Err(Kind::PermissionDenied)
    );
    assert_eq!(fixture.read(path).await, b"owner");
    fixture
        .files
        .set_permissions(fixture.task, path, SHARED)
        .await
        .unwrap();
    fixture
        .files
        .set_permissions(
            fixture.task,
            "/shared",
            Permissions::new_default(file_system::Kind::Directory),
        )
        .await
        .unwrap();
    fixture
        .save_as(MEMBER, path, b"member", SHARED, Replace)
        .await
        .unwrap();
    // Each user needs the search right on the directory.
    let private = Permissions::USER_FULL;
    fixture
        .files
        .set_permissions(fixture.task, "/shared", private)
        .await
        .unwrap();
    assert_eq!(
        fixture
            .save_as(MEMBER, path, b"other", SHARED, Replace)
            .await,
        Err(Kind::PermissionDenied)
    );
    fixture
        .files
        .set_permissions(fixture.task, "/shared", Permissions::DIRECTORY_DEFAULT)
        .await
        .unwrap();
    // Only the owner or root changes the permissions.
    assert_eq!(
        fixture
            .save_as(MEMBER, path, b"other", Permissions::ALL_FULL, Replace)
            .await,
        Err(Kind::PermissionDenied)
    );
    let statistics = fixture.statistics(path).await;
    assert_eq!((statistics.user, statistics.permissions), (OWNER, SHARED));
    assert_eq!(fixture.read(path).await, b"member");
    fixture
        .save_as(OWNER, path, b"owner", RECORD, Replace)
        .await
        .unwrap();
    assert_eq!(fixture.statistics(path).await.permissions, RECORD);
}

#[task::test]
async fn save_by_another_user_than_root_clears_the_set_user_and_set_group_bits() {
    let fixture = Fixture::new().await;
    let path = "/shared/program";
    let program = SHARED.set_special(Special::new(false, true, true));
    for user in [OWNER, MEMBER] {
        fixture
            .save_as(UserIdentifier::ROOT, path, b"root", program, Replace)
            .await
            .unwrap();
        fixture
            .files
            .set_ownership(fixture.task, path, Some(OWNER), Some(GROUP))
            .await
            .unwrap();
        assert_eq!(fixture.statistics(path).await.permissions, program);
        fixture
            .save_as(user, path, b"user", program, Replace)
            .await
            .unwrap();
        assert_eq!(fixture.statistics(path).await.permissions, SHARED);
    }
    fixture
        .save_as(OWNER, "/shared/new", b"user", program, CreateNew)
        .await
        .unwrap();
    assert_eq!(fixture.statistics("/shared/new").await.permissions, SHARED);
}

#[task::test]
async fn save_keeps_the_sticky_bit() {
    let fixture = Fixture::new().await;
    let sticky = SHARED.set_special(Special::new(true, false, false));
    for (user, mode) in [(OWNER, CreateNew), (OWNER, Replace), (MEMBER, Replace)] {
        // The other special bits are cleared, and the sticky bit stays.
        let all = SHARED.set_special(Special::new(true, true, true));
        fixture
            .save_as(user, "/shared/record", b"record", all, mode)
            .await
            .unwrap();
        let permissions = fixture.statistics("/shared/record").await.permissions;
        assert_eq!(permissions, sticky);
    }
}

#[task::test]
async fn save_replaces_an_entry_without_attributes() {
    for mode in [CreateNew, Replace] {
        let path = "/record";
        let fixture = Fixture::on(device_with_attribute_less_file(path)).await;
        // The entry has no owner, so the rights are those of a new file.
        assert_eq!(
            fixture.save_as(OWNER, path, b"owner", RECORD, mode).await,
            Err(Kind::PermissionDenied)
        );
        fixture
            .files
            .set_permissions(fixture.task, "/", Permissions::ALL_FULL)
            .await
            .unwrap();
        fixture
            .save_as(OWNER, path, b"owner", RECORD, mode)
            .await
            .unwrap();
        let statistics = fixture.statistics(path).await;
        assert_eq!((statistics.user, statistics.group), (OWNER, GROUP));
        assert_eq!(statistics.permissions, RECORD);
        assert_eq!(fixture.read(path).await, b"owner");
    }
}

#[task::test]
async fn save_writes_the_times_that_the_clock_gives() {
    const PATH: &str = "/record";
    let device = formatted_device();
    let created = Time::new(1_000);
    let changed = Time::new(2_000);
    for (seconds, contents, modification) in [
        (Some(1_000), b"first", created),
        (Some(2_000), b"other", changed),
        // Without UTC, a replacement keeps the times.
        (None, b"third", changed),
    ] {
        let (task, files, _) = spawn_at(device, seconds).await;
        File::save(files, task, &PATH, contents, RECORD, Replace)
            .await
            .unwrap();
        let statistics = files.get_statistics(&PATH).await.unwrap();
        assert_eq!(statistics.creation, created);
        assert_eq!(statistics.modification, modification);
        assert_eq!(statistics.status, modification);
        let mut stored = Vec::new();
        File::read_from_path(files, task, PATH, &mut stored)
            .await
            .unwrap();
        assert_eq!(stored, contents);
    }
    // A new file needs the time, as in an open that creates.
    let (task, files, _) = spawn_at(device, None).await;
    for mode in [CreateNew, Replace] {
        assert_eq!(
            File::save(files, task, &"/new", b"", RECORD, mode).await,
            Err(Kind::DeviceUnavailable)
        );
    }
    assert_eq!(
        files.get_statistics(&"/new").await.unwrap_err(),
        Kind::NotFound
    );
}

#[task::test]
async fn save_refuses_each_entry_that_is_not_a_regular_file() {
    let fixture = Fixture::new().await;
    let (task, files) = (fixture.task, fixture.files);
    let root = UserIdentifier::ROOT;
    fixture
        .save_as(root, "/target", b"target", RECORD, Replace)
        .await
        .unwrap();
    files
        .create_symlink(task, Path::new("/target"), Path::new("/link"))
        .await
        .unwrap();
    files.create_named_pipe(&"/pipe", 512, task).await.unwrap();
    for (path, error) in [
        ("/link", Kind::SymlinkLoop),
        ("/shared", Kind::IsADirectory),
        ("/", Kind::IsADirectory),
        ("/pipe", Kind::InvalidArgument),
        ("/target/", Kind::InvalidPath),
        ("/missing/record", Kind::NotFound),
    ] {
        assert_eq!(
            fixture.save_as(root, path, b"new", RECORD, Replace).await,
            Err(error),
            "{path}"
        );
    }
    for path in ["/link", "/shared", "/pipe"] {
        assert_eq!(
            fixture.save_as(root, path, b"new", RECORD, CreateNew).await,
            Err(Kind::AlreadyExists),
            "{path}"
        );
    }
    assert_eq!(fixture.read("/link").await, b"target");
}

#[task::test]
async fn save_and_open_handles() {
    let fixture = Fixture::new().await;
    let (task, files) = (fixture.task, fixture.files);
    let path = "/shared/record";
    fixture
        .save_as(OWNER, path, b"previous", RECORD, Replace)
        .await
        .unwrap();
    let mut reader = File::open(files, task, path, AccessFlags::Read.into())
        .await
        .unwrap();
    let writer = File::open(files, task, path, AccessFlags::Write.into())
        .await
        .unwrap();
    assert_eq!(
        fixture.save_as(OWNER, path, b"new", RECORD, Replace).await,
        Err(Kind::ResourceBusy)
    );
    writer.close(files).await.unwrap();
    fixture
        .save_as(OWNER, path, b"new", RECORD, Replace)
        .await
        .unwrap();
    let mut contents = Vec::new();
    reader.read_to_end(&mut contents, 64).await.unwrap();
    assert_eq!(contents, b"previous");
    reader.close(files).await.unwrap();
    assert_eq!(fixture.read(path).await, b"new");
}

#[task::test]
async fn file_system_without_the_operation_refuses_the_save() {
    let fixture = Fixture::new().await;
    let (task, files) = (fixture.task, fixture.files);
    files.create_directory(task, &"/memory").await.unwrap();
    files
        .mount_file_system(memory_file_system::FileSystem::new(), "/memory", task)
        .await
        .unwrap();
    assert_eq!(
        fixture
            .save_as(UserIdentifier::ROOT, "/memory/record", b"", RECORD, Replace)
            .await,
        Err(Kind::Unsupported)
    );
    assert_eq!(
        files.get_statistics(&"/memory/record").await.unwrap_err(),
        Kind::NotFound
    );
}

/// Save `new` over `previous`, or as a new file, with a power cut at each step.
async fn check_power_cuts(previous: Option<&[u8]>, new: &[u8], mode: SaveMode) {
    const PATH: &str = "/record";
    let device = formatted_device();
    let (task, files, _) = spawn(device).await;
    if let Some(previous) = previous {
        File::save(files, task, &PATH, previous, SHARED, CreateNew)
            .await
            .unwrap();
        files
            .set_ownership(task, PATH, Some(OWNER), Some(GROUP))
            .await
            .unwrap();
    }
    // Root saves the record. A replacement keeps the owner.
    let owner = previous.map_or(UserIdentifier::ROOT, |_| OWNER);
    let operations = check_each_power_cut(
        &device.image(),
        async |device| {
            let (task, files, _) = spawn(device).await;
            let _ = File::save(files, task, &PATH, new, RECORD, mode).await;
        },
        async |device, was_cut| {
            let (task, files, _) = spawn(device).await;
            let mut contents = Vec::new();
            let state = match File::read_from_path(files, task, PATH, &mut contents).await {
                Ok(()) => {
                    let statistics = files.get_statistics(&PATH).await.unwrap();
                    assert_eq!(statistics.user, owner);
                    Some((contents.as_slice(), statistics.permissions))
                }
                Err(Kind::NotFound) => None,
                Err(error) => panic!("{error:?}"),
            };
            if state != Some((new, RECORD)) {
                assert!(was_cut);
                assert_eq!(state, previous.map(|previous| (previous, SHARED)));
            }
        },
    )
    .await;
    assert!(operations > 0);
}

#[task::test]
async fn power_cut_during_a_save_leaves_the_previous_or_the_new_file() {
    let (small, large) = ([1; 20], [2; 3000]);
    for new in [small.as_slice(), &large] {
        check_power_cuts(None, new, CreateNew).await;
        check_power_cuts(None, new, Replace).await;
        check_power_cuts(Some(b"previous"), new, Replace).await;
        check_power_cuts(Some(&[3; 2000]), new, Replace).await;
    }
}
