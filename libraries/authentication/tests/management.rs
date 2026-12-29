#![cfg(all(target_os = "linux", feature = "user_management"))]
use core::assert_matches;

use authentication::{
    Context, Error,
    management::{
        Account, GroupInformation, add_group_member, create_account, create_group, delete_account,
        delete_group, disable_login, list_accounts, list_groups, remove_group_member,
        rename_account, set_password,
    },
    user::authenticate_user,
};
use core::{
    future::{Future, poll_fn},
    pin::pin,
    task::{Context as PollContext, Poll},
};
use file_system::{
    CharacterDevice, DirectBaseOperations, DirectBlockDevice, DirectSynchronousOperations,
    MemoryDevice, MountOperations, Path, Permissions, Size,
};
use std::sync::Mutex;
use users::{
    GroupIdentifier, UserIdentifier,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};
use virtual_file_system::{Directory, File, ItemStatic};
testing_support::instantiate_global_allocator!();

async fn random_password(context: &Context<'_>) -> String {
    let mut bytes = [0; 16];
    File::read_slice_from_path(
        context.virtual_file_system,
        context.task,
        "/devices/random/source",
        &mut bytes,
    )
    .await
    .unwrap();
    format!("{:032x}", u128::from_ne_bytes(bytes))
}

async fn mount(
    file_system: little_fs::FileSystem,
    random: &'static dyn CharacterDevice,
    create_hierarchy: bool,
) -> Context<'static> {
    let task_manager = task::test_manager();
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users_manager, time, file_system, 1).unwrap(),
    ));
    let task = task_manager.get_current_task_identifier().await;
    if create_hierarchy {
        virtual_file_system::hierarchy::create_default_hierarchy(vfs, task)
            .await
            .unwrap();
    } else {
        vfs.remove(task, &"/devices/random/source").await.unwrap();
    }
    vfs.mount_static(
        task,
        &"/devices/random/source",
        ItemStatic::CharacterDevice(random),
    )
    .await
    .unwrap();
    Context {
        virtual_file_system: vfs,
        task_manager,
        users_manager,
        task,
    }
}

/// A disk with the `sudo` group, an `alice` account in `sudo` and a `bob` account.
async fn fixture() -> (Context<'static>, UserIdentifier, UserIdentifier, String) {
    fixture_with_capacity(512 * 1024).await
}

async fn fixture_with_capacity(
    capacity: usize,
) -> (Context<'static>, UserIdentifier, UserIdentifier, String) {
    let file_system = little_fs::FileSystem::new_format(
        MemoryDevice::<512>::new_static(capacity),
        little_fs::Options::new(256),
    )
    .unwrap();
    let context = mount(file_system, &testing_support::RandomDevice, true).await;
    let password = random_password(&context).await;
    let (alice, bob) = populate(&context, &password).await;
    (context, alice, bob, password)
}

async fn populate(context: &Context<'static>, password: &str) -> (UserIdentifier, UserIdentifier) {
    authentication::group::create_group(context, SUDO_GROUP_NAME, Some(SUDO_GROUP_IDENTIFIER))
        .await
        .unwrap();
    let alice = create_account(context, "alice", password, None, true)
        .await
        .unwrap();
    let bob = create_account(context, "bob", password, None, false)
        .await
        .unwrap();
    (alice, bob)
}

fn copy(context: &Context<'static>) -> Context<'static> {
    Context {
        virtual_file_system: context.virtual_file_system,
        task_manager: context.task_manager,
        users_manager: context.users_manager,
        task: context.task,
    }
}

/// Reload every account into a fresh registry, as a reboot does.
async fn reload(context: &Context<'static>) -> Context<'static> {
    let users_manager: &'static users::Manager = Box::leak(Box::new(users::Manager::new()));
    let context = Context {
        users_manager,
        ..copy(context)
    };
    authentication::load_all_users_and_groups(&context)
        .await
        .unwrap();
    context
}

async fn exists(context: &Context<'_>, path: &str) -> bool {
    context
        .virtual_file_system
        .get_link_statistics(&path)
        .await
        .is_ok()
}

async fn read(context: &Context<'_>, path: &str) -> String {
    let mut bytes = Vec::new();
    File::read_from_path(context.virtual_file_system, context.task, &path, &mut bytes)
        .await
        .unwrap();
    String::from_utf8(bytes).unwrap()
}

async fn group(context: &Context<'_>, name: &str) -> GroupIdentifier {
    context.users_manager.get_group_identifier(name).unwrap()
}

#[task::test]
async fn accounts_and_groups_are_listed() {
    let (context, alice, bob, _) = fixture().await;
    let audio = create_group(&context, "audio", None).await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    disable_login(&context, "bob").await.unwrap();

    assert_eq!(
        list_accounts(&context).await.unwrap(),
        [
            Account {
                identifier: alice,
                name: "alice".into(),
                primary_group: GroupIdentifier::new(alice.as_u16()),
                supplementary_groups: vec![SUDO_GROUP_IDENTIFIER],
                login_disabled: false,
                password_set: true,
            },
            Account {
                identifier: bob,
                name: "bob".into(),
                primary_group: GroupIdentifier::new(bob.as_u16()),
                supplementary_groups: vec![audio],
                login_disabled: true,
                password_set: false,
            },
        ]
    );
    let groups = list_groups(&context).await;
    let mut names: Vec<_> = groups.iter().map(|group| group.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["alice", "audio", "bob", "root", "sudo"]);
    assert!(groups.contains(&GroupInformation {
        identifier: GroupIdentifier::new(alice.as_u16()),
        name: "alice".into(),
        members: vec![],
    }));
    assert!(groups.contains(&GroupInformation {
        identifier: SUDO_GROUP_IDENTIFIER,
        name: SUDO_GROUP_NAME.into(),
        members: vec![alice],
    }));
    assert!(groups.contains(&GroupInformation {
        identifier: audio,
        name: "audio".into(),
        members: vec![bob],
    }));
}

#[task::test]
async fn account_listing_skips_invalid_records() {
    let (context, alice, _, _) = fixture().await;
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/users/bob",
        b"",
    )
    .await
    .unwrap();

    let accounts = list_accounts(&context).await.unwrap();
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].identifier, alice);
}

#[task::test]
async fn created_accounts_keep_their_sudo_membership_after_a_reload() {
    let (context, alice, bob, password) = fixture().await;
    let boot = reload(&context).await;
    assert!(boot.users_manager.is_in_group(alice, SUDO_GROUP_IDENTIFIER));
    assert!(!boot.users_manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));
    assert_eq!(
        authenticate_user(&boot, "bob", &password).await.unwrap(),
        bob
    );
}

#[task::test]
async fn sudo_membership_requires_the_sudo_group() {
    let file_system = little_fs::FileSystem::new_format(
        MemoryDevice::<512>::new_static(512 * 1024),
        little_fs::Options::new(256),
    )
    .unwrap();
    let context = mount(file_system, &testing_support::RandomDevice, true).await;
    let password = random_password(&context).await;
    assert_matches!(
        create_account(&context, "alice", &password, None, true).await,
        Err(Error::UnknownGroup)
    );
    assert!(!exists(&context, "/system/accounts/users/alice").await);
}

#[task::test]
async fn deleting_an_account_keeps_its_home_by_default() {
    let (context, _, bob, _) = fixture().await;
    create_group(&context, "audio", None).await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    add_group_member(&context, "sudo", "bob").await.unwrap();

    delete_account(&context, "bob", false).await.unwrap();

    assert!(!exists(&context, "/system/accounts/users/bob").await);
    assert!(!exists(&context, "/system/accounts/groups/bob").await);
    assert!(exists(&context, "/users/bob").await);
    assert!(
        read(&context, "/system/accounts/groups/audio")
            .await
            .contains(r#""users":[]"#)
    );
    let manager = context.users_manager;
    assert!(!manager.exists_user(bob).unwrap());
    assert!(
        !manager
            .exists_group(GroupIdentifier::new(bob.as_u16()))
            .unwrap()
    );
    assert!(!manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));
    let boot = reload(&context).await;
    assert!(!boot.users_manager.exists_user(bob).unwrap());
    assert!(
        boot.users_manager
            .get_group_users(group(&boot, "audio").await)
            .unwrap()
            .is_empty()
    );
    assert_matches!(
        delete_account(&context, "bob", false).await,
        Err(Error::UnknownAccount)
    );
}

#[task::test]
async fn a_kept_home_goes_to_root() {
    let (context, _, _, password) = fixture().await;
    context
        .virtual_file_system
        .set_permissions(
            context.task,
            "/users/bob",
            Permissions::from_octal(0o755).unwrap(),
        )
        .await
        .unwrap();

    delete_account(&context, "bob", false).await.unwrap();

    let home = context
        .virtual_file_system
        .get_statistics(&"/users/bob")
        .await
        .unwrap();
    assert_eq!(home.user, UserIdentifier::ROOT);
    assert_eq!(home.group, GroupIdentifier::ROOT);
    assert_eq!(home.permissions, Permissions::USER_FULL);
    // The identifier is free again, so only the owner keeps the home closed.
    assert_matches!(
        create_account(&context, "bob", &password, None, false).await,
        Err(Error::UserHomeAlreadyUsed)
    );
}

#[task::test]
async fn deleting_an_account_can_remove_its_home() {
    let (context, _, _, _) = fixture().await;
    let vfs = context.virtual_file_system;
    let task = context.task;
    for path in ["/users/bob/documents", "/users/bob/documents/notes"] {
        Directory::create(vfs, task, path).await.unwrap();
    }
    for path in [
        "/users/bob/readme.md",
        "/users/bob/documents/a.txt",
        "/users/bob/documents/notes/b.txt",
    ] {
        File::write_to_path(vfs, task, path, b"data").await.unwrap();
    }

    let target = "/users/alice/example.txt";
    File::write_to_path(vfs, task, target, b"saved")
        .await
        .unwrap();
    vfs.create_symlink(
        task,
        Path::from_str("/users/alice"),
        Path::from_str("/users/bob/documents/link"),
    )
    .await
    .unwrap();

    delete_account(&context, "bob", true).await.unwrap();
    assert!(!exists(&context, "/users/bob").await);
    assert_eq!(read(&context, target).await, "saved");
}

#[task::test]
async fn a_large_home_is_removed_by_a_second_attempt() {
    let (context, _, _, _) = fixture_with_capacity(4 * 1024 * 1024).await;
    let vfs = context.virtual_file_system;
    let task = context.task;
    // More entries than one attempt visits. Small directories keep the test fast.
    for directory in 0..41 {
        let directory = std::format!("/users/bob/{directory}");
        Directory::create(vfs, task, directory.as_str())
            .await
            .unwrap();
        for file in 0..100 {
            let path = std::format!("{directory}/{file}");
            File::write_to_path(vfs, task, path.as_str(), b"")
                .await
                .unwrap();
        }
    }

    assert_matches!(
        delete_account(&context, "bob", true).await,
        Err(Error::HomeRemovalIncomplete)
    );
    assert!(exists(&context, "/users/bob").await);
    delete_account(&context, "bob", true).await.unwrap();
    assert!(!exists(&context, "/users/bob").await);
}

/// Make nested directories under `top` and one file whose path has the largest
/// length that the file system accepts.
async fn fill_to_the_path_limit(context: &Context<'_>, top: &str) {
    const MAXIMUM_PATH_LENGTH: usize = 4096;
    let vfs = context.virtual_file_system;
    let task = context.task;
    let name = "n".repeat(50);
    let mut path = std::string::String::from(top);
    Directory::create(vfs, task, path.as_str()).await.unwrap();
    while path.len() + 2 * (name.len() + 1) <= MAXIMUM_PATH_LENGTH {
        path = std::format!("{path}/{name}");
        Directory::create(vfs, task, path.as_str()).await.unwrap();
    }
    let file = "f".repeat(MAXIMUM_PATH_LENGTH - path.len() - 1);
    path = std::format!("{path}/{file}");
    File::write_to_path(vfs, task, path.as_str(), b"")
        .await
        .unwrap();
}

#[task::test]
async fn a_home_with_long_paths_is_removed() {
    let (context, _, _, _) = fixture_with_capacity(4 * 1024 * 1024).await;
    let vfs = context.virtual_file_system;
    // A path at the limit.
    fill_to_the_path_limit(&context, "/users/bob/at").await;
    // A tree that a rename of its parent made too long.
    fill_to_the_path_limit(&context, "/users/bob/over").await;
    vfs.rename(
        context.task,
        &"/users/bob/over",
        &std::format!("/users/bob/{}", "o".repeat(100)).as_str(),
    )
    .await
    .unwrap();

    delete_account(&context, "bob", true).await.unwrap();
    assert!(!exists(&context, "/users/bob").await);
}

#[task::test]
async fn a_home_owned_by_another_account_is_not_removed() {
    let (context, _, _, _) = fixture().await;
    let alice_home = context
        .virtual_file_system
        .get_statistics(&"/users/alice")
        .await
        .unwrap();
    context
        .virtual_file_system
        .set_ownership(context.task, "/users/bob", Some(alice_home.user), None)
        .await
        .unwrap();
    assert_matches!(
        delete_account(&context, "bob", true).await,
        Err(Error::UserHomeAlreadyUsed)
    );
    assert!(exists(&context, "/system/accounts/users/bob").await);
    assert!(exists(&context, "/users/bob").await);
}

#[task::test]
async fn the_last_sudo_member_that_can_log_in_is_kept() {
    let (context, _, _, password) = fixture().await;
    for result in [
        delete_account(&context, "alice", false).await,
        disable_login(&context, "alice").await,
        remove_group_member(&context, SUDO_GROUP_NAME, "alice").await,
    ] {
        assert_matches!(result, Err(Error::LastSudoMember));
    }

    // A sudo member with login disabled does not count.
    add_group_member(&context, SUDO_GROUP_NAME, "bob")
        .await
        .unwrap();
    disable_login(&context, "bob").await.unwrap();
    assert_matches!(
        disable_login(&context, "alice").await,
        Err(Error::LastSudoMember)
    );

    // A second sudo member that can log in permits the change.
    set_password(&context, "bob", &password).await.unwrap();
    remove_group_member(&context, SUDO_GROUP_NAME, "alice")
        .await
        .unwrap();
    assert_matches!(
        delete_account(&context, "bob", false).await,
        Err(Error::LastSudoMember)
    );
    let boot = reload(&context).await;
    let alice = boot.users_manager.get_user_identifier("alice").unwrap();
    assert!(!boot.users_manager.is_in_group(alice, SUDO_GROUP_IDENTIFIER));
}

#[task::test]
async fn renaming_an_account() {
    let (context, alice, _, password) = fixture().await;
    rename_account(&context, "alice", "alicia").await.unwrap();
    assert_eq!(
        authenticate_user(&context, "alicia", &password)
            .await
            .unwrap(),
        alice
    );
    assert_matches!(
        rename_account(&context, "alicia", "bob").await,
        Err(Error::FailedToRenameUser(users::Error::DuplicateUserName))
    );
}

#[task::test]
async fn root_sets_a_password_without_the_old_one() {
    let (context, _, bob, password) = fixture().await;
    let replacement = random_password(&context).await;
    set_password(&context, "bob", &replacement).await.unwrap();
    assert_matches!(
        authenticate_user(&context, "bob", &password).await,
        Err(Error::InvalidPassword)
    );
    assert_eq!(
        authenticate_user(&context, "bob", &replacement)
            .await
            .unwrap(),
        bob
    );
    let empty = String::new();
    assert_matches!(
        set_password(&context, "bob", &empty).await,
        Err(Error::EmptyPassword)
    );
}

#[task::test]
async fn login_can_be_disabled_and_enabled() {
    let (context, _, bob, password) = fixture().await;
    disable_login(&context, "bob").await.unwrap();
    disable_login(&context, "bob").await.unwrap();
    assert!(context.users_manager.is_login_disabled(bob).unwrap());
    assert_matches!(
        authenticate_user(&context, "bob", &password).await,
        Err(Error::LoginDisabled)
    );
    let boot = reload(&context).await;
    assert!(boot.users_manager.is_login_disabled(bob).unwrap());

    let replacement = random_password(&context).await;
    set_password(&context, "bob", &replacement).await.unwrap();
    assert!(!context.users_manager.is_login_disabled(bob).unwrap());
    assert_eq!(
        authenticate_user(&context, "bob", &replacement)
            .await
            .unwrap(),
        bob
    );
}

#[task::test]
async fn a_login_disabled_during_the_password_check_is_refused() {
    let (context, _, _, password) = fixture().await;
    let mut login = pin!(authenticate_user(&context, "bob", &password));
    // The derivation yields 31 times. The record read before it yields less
    // than 20 times.
    for _ in 0..20 {
        poll_fn(|poll_context| {
            assert!(login.as_mut().poll(poll_context).is_pending());
            Poll::Ready(())
        })
        .await;
    }
    disable_login(&context, "bob").await.unwrap();
    assert_matches!(login.await, Err(Error::LoginDisabled));
}

#[task::test]
async fn groups_are_created_and_deleted() {
    let (context, _, bob, _) = fixture().await;
    let audio = create_group(&context, "audio", Some(GroupIdentifier::new(2000)))
        .await
        .unwrap();
    assert_eq!(audio, GroupIdentifier::new(2000));
    assert_matches!(
        create_group(&context, "../audio", None).await,
        Err(Error::InvalidGroupName)
    );
    assert_matches!(
        create_group(&context, "audio", None).await,
        Err(Error::FailedToAddGroup(users::Error::DuplicateGroupName))
    );
    add_group_member(&context, "audio", "bob").await.unwrap();

    delete_group(&context, "audio").await.unwrap();
    assert!(!exists(&context, "/system/accounts/groups/audio").await);
    assert!(!context.users_manager.exists_group(audio).unwrap());
    assert!(!context.users_manager.is_in_group(bob, audio));

    for (name, expected) in [
        ("audio", "unknown"),
        ("missing", "unknown"),
        ("root", "unknown"),
        (SUDO_GROUP_NAME, "reserved"),
        ("bob", "primary"),
    ] {
        match (delete_group(&context, name).await, expected) {
            (Err(Error::UnknownGroup), "unknown")
            | (Err(Error::ReservedGroup), "reserved")
            | (Err(Error::PrimaryGroup), "primary") => {}
            _ => panic!("Unexpected group removal result for {name}"),
        }
    }
}

#[task::test]
async fn group_members_are_added_and_removed() {
    let (context, alice, bob, _) = fixture().await;
    let audio = create_group(&context, "audio", None).await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    add_group_member(&context, "bob", "bob").await.unwrap();
    add_group_member(&context, SUDO_GROUP_NAME, "bob")
        .await
        .unwrap();
    assert!(
        read(&context, "/system/accounts/users/bob")
            .await
            .contains(r#""sudo":true"#)
    );

    let boot = reload(&context).await;
    assert_eq!(boot.users_manager.get_group_users(audio).unwrap(), [bob]);
    assert!(boot.users_manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));

    remove_group_member(&context, "audio", "bob").await.unwrap();
    remove_group_member(&context, "audio", "bob").await.unwrap();
    remove_group_member(&context, SUDO_GROUP_NAME, "bob")
        .await
        .unwrap();
    assert_matches!(
        remove_group_member(&context, "bob", "bob").await,
        Err(Error::PrimaryGroup)
    );
    let boot = reload(&context).await;
    assert!(!boot.users_manager.is_in_group(bob, audio));
    assert!(!boot.users_manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));
    assert!(boot.users_manager.is_in_group(alice, SUDO_GROUP_IDENTIFIER));
}

#[task::test]
async fn unknown_accounts_and_groups_are_refused() {
    let (context, _, _, password) = fixture().await;
    for result in [
        delete_account(&context, "carol", false).await,
        delete_account(&context, "../groups/bob", false).await,
        delete_account(&context, "root", false).await,
        rename_account(&context, "carol", "caroline").await,
        rename_account(&context, "carol", "carol").await,
        disable_login(&context, "carol").await,
        set_password(&context, "carol", &password).await,
        add_group_member(&context, "bob", "carol").await,
        remove_group_member(&context, "bob", "carol").await,
    ] {
        assert_matches!(result, Err(Error::UnknownAccount));
    }
    for result in [
        add_group_member(&context, "missing", "bob").await,
        remove_group_member(&context, "missing", "bob").await,
        delete_group(&context, "missing").await,
    ] {
        assert_matches!(result, Err(Error::UnknownGroup));
    }
}

#[task::test]
async fn only_root_manages_accounts_and_groups() {
    let (context, alice, _, password) = fixture().await;
    context.task_manager.set_user(context.task, alice).unwrap();
    let results = [
        list_accounts(&context).await.map(|_| ()),
        create_account(&context, "carol", &password, None, false)
            .await
            .map(|_| ()),
        delete_account(&context, "bob", false).await,
        rename_account(&context, "bob", "robert").await,
        set_password(&context, "bob", &password).await,
        disable_login(&context, "bob").await,
        create_group(&context, "audio", None).await.map(|_| ()),
        delete_group(&context, "bob").await,
        add_group_member(&context, SUDO_GROUP_NAME, "bob").await,
        remove_group_member(&context, SUDO_GROUP_NAME, "alice").await,
    ];
    context
        .task_manager
        .set_user(context.task, UserIdentifier::ROOT)
        .unwrap();
    for result in results {
        assert_matches!(result, Err(Error::PermissionDenied));
    }
    // Listing groups reads only memory and is available to every account.
    assert_eq!(list_groups(&context).await.len(), 4);
    assert!(exists(&context, "/system/accounts/users/bob").await);
    assert!(!exists(&context, "/system/accounts/users/carol").await);
}

/// Rewritable storage that stops accepting writes at the selected cut.
struct CutDevice {
    memory: MemoryDevice<512>,
    state: Mutex<(usize, usize)>,
}

impl CutDevice {
    const CAPACITY: usize = 64 * 1024;

    fn set_limit(&self, limit: usize) {
        *self.state.lock().unwrap() = (0, limit);
    }

    fn writes(&self) -> usize {
        self.state.lock().unwrap().0
    }
}

impl DirectBaseOperations for CutDevice {
    fn read(
        &self,
        context: &mut PollContext<'_>,
        bytes: &mut [u8],
        position: Size,
    ) -> Poll<io_error::Result<usize>> {
        self.memory.read(context, bytes, position)
    }

    fn write(
        &self,
        context: &mut PollContext<'_>,
        bytes: &[u8],
        position: Size,
    ) -> Poll<io_error::Result<usize>> {
        let mut state = self.state.lock().unwrap();
        if state.0 >= state.1 {
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        state.0 += 1;
        self.memory.write(context, bytes, position)
    }

    fn control(
        &self,
        context: &mut PollContext<'_>,
        command: file_system::ControlCommandIdentifier,
        input: &shared::AnyByLayout,
        output: &mut shared::AnyByLayout,
    ) -> Poll<io_error::Result<()>> {
        self.memory.control(context, command, input, output)
    }
}

impl MountOperations for CutDevice {}
impl DirectBlockDevice for CutDevice {}

async fn remount(device: &'static CutDevice) -> Context<'static> {
    let disk = little_fs::FileSystem::new(device, little_fs::Options::new(256)).unwrap();
    let boot = mount(disk, &testing_support::RandomDevice, false).await;
    authentication::load_all_users_and_groups(&boot)
        .await
        .unwrap();
    boot
}

#[task::test]
async fn account_deletion_recovers_after_each_write() {
    let device: &'static CutDevice = Box::leak(Box::new(CutDevice {
        memory: MemoryDevice::new(CutDevice::CAPACITY),
        state: Mutex::new((0, usize::MAX)),
    }));
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    let context = mount(file_system, &testing_support::RandomDevice, true).await;
    let password = random_password(&context).await;
    let (_, bob) = populate(&context, &password).await;
    create_group(&context, "audio", None).await.unwrap();
    add_group_member(&context, "audio", "bob").await.unwrap();
    add_group_member(&context, SUDO_GROUP_NAME, "bob")
        .await
        .unwrap();
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/users/bob/notes.txt",
        b"data",
    )
    .await
    .unwrap();
    let mut image = vec![0; CutDevice::CAPACITY];
    assert_eq!(
        device.memory.read_sync(&mut image, 0),
        Ok(CutDevice::CAPACITY)
    );

    let context = remount(device).await;
    device.set_limit(usize::MAX);
    delete_account(&context, "bob", true).await.unwrap();
    let writes = device.writes();

    let mut orphan_group = false;
    for cut in 0..=writes {
        assert_eq!(device.memory.write_sync(&image, 0), Ok(CutDevice::CAPACITY));
        let context = remount(device).await;
        device.set_limit(cut);
        let _ = delete_account(&context, "bob", true).await;
        let manager = context.users_manager;
        assert_eq!(
            manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER),
            manager.exists_user(bob).unwrap(),
            "in-memory membership after write {cut}/{writes}"
        );

        // Remount without flushing or unmounting the interrupted file system.
        device.set_limit(usize::MAX);
        let boot = remount(device).await;
        if boot.users_manager.exists_user(bob).unwrap() {
            delete_account(&boot, "bob", true)
                .await
                .unwrap_or_else(|error| panic!("retry after write {cut}/{writes}: {error:?}"));
        } else if boot.users_manager.get_group_identifier("bob").is_ok() {
            orphan_group = true;
            delete_group(&boot, "bob")
                .await
                .unwrap_or_else(|error| panic!("group after write {cut}/{writes}: {error:?}"));
        }
        let boot = remount(device).await;
        let manager = boot.users_manager;
        assert!(!manager.exists_user(bob).unwrap(), "{cut}/{writes}");
        assert!(manager.get_group_identifier("bob").is_err());
        assert!(!exists(&boot, "/users/bob").await, "{cut}/{writes}");
        assert!(
            manager
                .get_group_users(group(&boot, "audio").await)
                .unwrap()
                .is_empty()
        );
        assert!(!manager.is_in_group(bob, SUDO_GROUP_IDENTIFIER));
        assert!(authenticate_user(&boot, "alice", &password).await.is_ok());
    }
    assert!(orphan_group);
    eprintln!("Verified {} LittleFS power-cut points", writes + 1);
}

#[task::test]
async fn the_root_group_accepts_no_member() {
    let (context, _, bob, _) = fixture().await;
    // Xila writes no record for the root group. An image or root can.
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        "/system/accounts/groups/root",
        br#"{"identifier":0,"name":"root","users":[]}"#,
    )
    .await
    .unwrap();

    assert_matches!(
        add_group_member(&context, "root", "bob").await,
        Err(Error::ReservedGroup)
    );
    assert!(
        !context
            .users_manager
            .is_in_group(bob, GroupIdentifier::ROOT)
    );
}
