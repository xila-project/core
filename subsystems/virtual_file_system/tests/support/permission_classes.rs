//! Permission checks of path resolution, by permission class.
//!
//! The tests use the public functions only, so they do not depend on how the
//! resolver reads group membership.

use super::*;
use file_system::Permissions;
use io_error::Kind;
use users::{GroupIdentifier, UserIdentifier};

const STAFF: GroupIdentifier = GroupIdentifier::new(2000);
const EVERYONE: GroupIdentifier = GroupIdentifier::new(3000);
const ROOT: UserIdentifier = UserIdentifier::ROOT;
/// Owns the test entries.
const OWNER: UserIdentifier = UserIdentifier::new(1001);
/// Added to `STAFF` after the account was registered.
const MEMBER: UserIdentifier = UserIdentifier::new(1002);
/// Has `STAFF` as its primary group.
const PRIMARY_MEMBER: UserIdentifier = UserIdentifier::new(1003);
/// Is in neither the owner class nor the group class.
const STRANGER: UserIdentifier = UserIdentifier::new(1004);

struct Fixture {
    task: TaskIdentifier,
    vfs: &'static VirtualFileSystem,
}

impl Fixture {
    async fn new() -> Self {
        let (task, vfs) = initialize().await;
        vfs.set_permissions(task, "/", Permissions::DIRECTORY_DEFAULT)
            .await
            .unwrap();
        let users = vfs.users_manager();
        users.add_group(STAFF, "staff", &[]).await.unwrap();
        users.add_group(EVERYONE, "everyone", &[]).await.unwrap();
        for (user, name, group) in [
            (OWNER, "owner", EVERYONE),
            (MEMBER, "member", EVERYONE),
            (PRIMARY_MEMBER, "primary", STAFF),
            (STRANGER, "stranger", EVERYONE),
        ] {
            users.add_user(user, name, group, "/").await.unwrap();
        }
        users.add_to_group(MEMBER, STAFF).await.unwrap();
        Self { task, vfs }
    }

    async fn act_as(&self, user: UserIdentifier) {
        self.vfs
            .task_manager()
            .set_user(self.task, user)
            .await
            .unwrap();
    }

    /// Create a file or a directory as root, then give it an owner, a group and a mode.
    async fn create(&self, path: &str, directory: bool, owner: UserIdentifier, mode: u16) {
        self.act_as(ROOT).await;
        if directory {
            self.vfs.create_directory(self.task, &path).await.unwrap();
        } else {
            File::write_to_path(self.vfs, self.task, path, b"data")
                .await
                .unwrap();
        }
        self.vfs
            .set_ownership(self.task, path, Some(owner), Some(STAFF))
            .await
            .unwrap();
        self.set_mode(path, mode).await;
    }

    async fn set_mode(&self, path: &str, mode: u16) {
        self.act_as(ROOT).await;
        self.vfs
            .set_permissions(self.task, path, Permissions::from_octal(mode).unwrap())
            .await
            .unwrap();
    }

    async fn open(
        &self,
        user: UserIdentifier,
        path: &str,
        access: AccessFlags,
    ) -> Result<(), Kind> {
        self.act_as(user).await;
        File::open(self.vfs, self.task, path, access.into())
            .await
            .map(drop)
    }
}

/// The three permission bits that a mode gives to a class.
fn class_bits(mode: u16, shift: u16) -> u16 {
    (mode >> shift) & 0o7
}

#[task::test]
async fn each_user_gets_exactly_one_permission_class() {
    let fixture = Fixture::new().await;
    fixture.create("/file", false, OWNER, 0o000).await;

    // Each class gets each of read and write alone, then the mixed cases where a
    // class with fewer rights must not fall through to a class with more rights.
    for mode in [
        0o000, 0o400, 0o200, 0o040, 0o020, 0o004, 0o002, 0o066, 0o606, 0o660, 0o466, 0o646, 0o664,
        0o666,
    ] {
        fixture.set_mode("/file", mode).await;
        for (user, shift) in [(OWNER, 6), (MEMBER, 3), (PRIMARY_MEMBER, 3), (STRANGER, 0)] {
            for (access, bit) in [(AccessFlags::Read, 0o4), (AccessFlags::Write, 0o2)] {
                let expected = if class_bits(mode, shift) & bit != 0 {
                    Ok(())
                } else {
                    Err(Kind::PermissionDenied)
                };
                assert_eq!(
                    fixture.open(user, "/file", access).await,
                    expected,
                    "mode {mode:o}, user {user:?}, access {access:?}"
                );
            }
        }
        // Root has no class: every mode grants it.
        for access in [AccessFlags::Read, AccessFlags::Write] {
            assert_eq!(
                fixture.open(ROOT, "/file", access).await,
                Ok(()),
                "mode {mode:o}"
            );
        }
    }
}

#[task::test]
async fn resolution_needs_search_permission_on_each_directory() {
    let fixture = Fixture::new().await;
    fixture.create("/outer", true, OWNER, 0o755).await;
    fixture.create("/outer/inner", true, OWNER, 0o755).await;
    fixture
        .create("/outer/inner/file", false, OWNER, 0o666)
        .await;
    let path = "/outer/inner/file";

    for directory in ["/outer", "/outer/inner"] {
        for (mode, allowed) in [
            // Search for the owner only.
            (0o700, [true, false, false, false]),
            // Search for the group class only: the owner is denied.
            (0o070, [false, true, true, false]),
            // Search for the other class only: owner and group members are denied.
            (0o007, [false, false, false, true]),
            // Read and write without search give no access to the entries.
            (0o666, [false, false, false, false]),
            (0o750, [true, true, true, false]),
            (0o705, [true, false, false, true]),
        ] {
            fixture.set_mode(directory, mode).await;
            for (user, allowed) in [OWNER, MEMBER, PRIMARY_MEMBER, STRANGER]
                .into_iter()
                .zip(allowed)
            {
                let expected = if allowed {
                    Ok(())
                } else {
                    Err(Kind::PermissionDenied)
                };
                assert_eq!(
                    fixture.open(user, path, AccessFlags::Read).await,
                    expected,
                    "{directory} mode {mode:o}, user {user:?}"
                );
                fixture.act_as(user).await;
                assert_eq!(
                    fixture
                        .vfs
                        .get_statistics_for_task(fixture.task, &path)
                        .await
                        .map(drop),
                    expected,
                    "statistics, {directory} mode {mode:o}, user {user:?}"
                );
            }
            assert_eq!(fixture.open(ROOT, path, AccessFlags::Read).await, Ok(()));
        }
        fixture.set_mode(directory, 0o755).await;
    }
}

#[task::test]
async fn resolution_through_a_link_checks_the_target_directories() {
    let fixture = Fixture::new().await;
    fixture.create("/private", true, OWNER, 0o750).await;
    fixture.create("/private/file", false, OWNER, 0o666).await;
    fixture.act_as(ROOT).await;
    fixture
        .vfs
        .create_symlink(
            fixture.task,
            Path::from_str("/private/file"),
            Path::from_str("/link"),
        )
        .await
        .unwrap();

    for (user, expected) in [
        (OWNER, Ok(())),
        (MEMBER, Ok(())),
        (PRIMARY_MEMBER, Ok(())),
        (STRANGER, Err(Kind::PermissionDenied)),
        (ROOT, Ok(())),
    ] {
        assert_eq!(
            fixture.open(user, "/link", AccessFlags::Read).await,
            expected,
            "user {user:?}"
        );
    }
}

#[task::test]
async fn a_final_link_is_followed_only_on_request() {
    let fixture = Fixture::new().await;
    fixture.create("/root", true, OWNER, 0o755).await;
    fixture.create("/root/private", true, OWNER, 0o750).await;
    fixture
        .create("/root/private/file", false, OWNER, 0o666)
        .await;
    fixture.act_as(ROOT).await;
    fixture
        .vfs
        .create_symlink(
            fixture.task,
            Path::from_str("private/file"),
            Path::from_str("/root/link"),
        )
        .await
        .unwrap();
    let root = Path::from_str("/root");

    // The link is in a directory that each user can search. Its target is in a
    // directory that the stranger cannot search.
    for (user, followed) in [
        (MEMBER, Ok(file_system::Kind::File)),
        (STRANGER, Err(Kind::PermissionDenied)),
    ] {
        fixture.act_as(user).await;
        // A lookup that declines to follow the final link stops at the link: it
        // does not read the directories of the target.
        assert_eq!(
            fixture
                .vfs
                .get_statistics_beneath(fixture.task, &"link", false, root)
                .await
                .map(|statistics| statistics.kind),
            Ok(file_system::Kind::SymbolicLink),
            "user {user:?}"
        );
        assert_eq!(
            fixture
                .vfs
                .get_statistics_beneath(fixture.task, &"link", true, root)
                .await
                .map(|statistics| statistics.kind),
            followed,
            "user {user:?}"
        );
    }

    // A removal acts on the link, never on its target.
    fixture.act_as(ROOT).await;
    fixture
        .vfs
        .remove(fixture.task, "/root/link")
        .await
        .unwrap();
    assert_eq!(
        fixture
            .vfs
            .get_statistics_beneath(fixture.task, &"link", false, root)
            .await
            .map(|statistics| statistics.kind),
        Err(Kind::NotFound)
    );
    assert_eq!(
        fixture
            .open(OWNER, "/root/private/file", AccessFlags::Read)
            .await,
        Ok(())
    );
}

#[task::test]
async fn lookups_beneath_a_root_check_the_same_classes() {
    let fixture = Fixture::new().await;
    fixture.create("/root", true, OWNER, 0o755).await;
    fixture.create("/root/shared", true, OWNER, 0o750).await;
    fixture
        .create("/root/shared/file", false, OWNER, 0o640)
        .await;

    for (user, expected) in [
        (OWNER, Ok(())),
        (MEMBER, Ok(())),
        (PRIMARY_MEMBER, Ok(())),
        (STRANGER, Err(Kind::PermissionDenied)),
        (ROOT, Ok(())),
    ] {
        fixture.act_as(user).await;
        assert_eq!(
            fixture
                .vfs
                .open_beneath(
                    &"shared/file",
                    AccessFlags::Read.into(),
                    fixture.task,
                    Path::from_str("/root"),
                )
                .await
                .map(drop),
            expected,
            "user {user:?}"
        );
    }

    // The root itself needs search permission from its own class.
    fixture.set_mode("/root", 0o705).await;
    for (user, expected) in [
        (MEMBER, Err(Kind::PermissionDenied)),
        (STRANGER, Err(Kind::PermissionDenied)),
    ] {
        fixture.act_as(user).await;
        assert_eq!(
            fixture
                .vfs
                .open_beneath(
                    &"shared/file",
                    AccessFlags::Read.into(),
                    fixture.task,
                    Path::from_str("/root"),
                )
                .await
                .map(drop),
            expected,
            "user {user:?}"
        );
    }
}

#[task::test]
async fn namespace_changes_need_write_and_search_on_the_parent() {
    let fixture = Fixture::new().await;
    fixture.create("/group", true, OWNER, 0o770).await;
    let (task, vfs) = (fixture.task, fixture.vfs);

    // Search without write: the group class cannot create an entry.
    fixture.set_mode("/group", 0o750).await;
    fixture.act_as(MEMBER).await;
    assert_eq!(
        vfs.create_directory(task, &"/group/denied").await,
        Err(Kind::PermissionDenied)
    );

    fixture.set_mode("/group", 0o770).await;
    fixture.act_as(STRANGER).await;
    assert_eq!(
        vfs.create_directory(task, &"/group/denied").await,
        Err(Kind::PermissionDenied)
    );
    for (user, name) in [
        (MEMBER, "/group/member"),
        (PRIMARY_MEMBER, "/group/primary"),
    ] {
        fixture.act_as(user).await;
        assert_eq!(vfs.create_directory(task, &name).await, Ok(()));
    }

    fixture.act_as(STRANGER).await;
    assert_eq!(
        vfs.rename(task, &"/group/member", &"/group/renamed").await,
        Err(Kind::PermissionDenied)
    );
    assert_eq!(
        vfs.remove(task, "/group/member").await,
        Err(Kind::PermissionDenied)
    );
    fixture.act_as(PRIMARY_MEMBER).await;
    assert_eq!(
        vfs.rename(task, &"/group/member", &"/group/renamed").await,
        Ok(())
    );
    fixture.act_as(MEMBER).await;
    assert_eq!(vfs.remove(task, "/group/renamed").await, Ok(()));
    assert_eq!(vfs.remove(task, "/group/primary").await, Ok(()));
}

#[task::test]
async fn the_next_check_sees_a_membership_change() {
    let fixture = Fixture::new().await;
    fixture.create("/directory", true, OWNER, 0o750).await;
    fixture.create("/directory/file", false, OWNER, 0o060).await;
    let path = "/directory/file";

    assert_eq!(
        fixture.open(STRANGER, path, AccessFlags::Read).await,
        Err(Kind::PermissionDenied)
    );
    fixture
        .vfs
        .users_manager()
        .add_to_group(STRANGER, STAFF)
        .await
        .unwrap();
    assert_eq!(
        fixture.open(STRANGER, path, AccessFlags::Read).await,
        Ok(())
    );
    assert_eq!(
        fixture.open(STRANGER, path, AccessFlags::Write).await,
        Ok(())
    );
}

#[task::test]
async fn a_group_without_a_record_selects_the_other_class() {
    let fixture = Fixture::new().await;
    fixture.create("/file", false, OWNER, 0o060).await;
    fixture.act_as(ROOT).await;
    let unknown = GroupIdentifier::new(4242);
    assert!(
        !fixture
            .vfs
            .users_manager()
            .exists_group(unknown)
            .await
            .unwrap()
    );
    fixture
        .vfs
        .set_ownership(fixture.task, "/file", None, Some(unknown))
        .await
        .unwrap();

    for user in [MEMBER, PRIMARY_MEMBER, STRANGER] {
        assert_eq!(
            fixture.open(user, "/file", AccessFlags::Read).await,
            Err(Kind::PermissionDenied),
            "user {user:?}"
        );
    }
    fixture.set_mode("/file", 0o064).await;
    for user in [MEMBER, PRIMARY_MEMBER, STRANGER] {
        assert_eq!(
            fixture.open(user, "/file", AccessFlags::Read).await,
            Ok(()),
            "user {user:?}"
        );
    }
}
