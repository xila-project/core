//! The rules of a path walk, on each type of backend.
//!
//! LittleFS takes paths. The simulated backend looks up each entry in an open directory,
//! and it panics if the walk gives it a path. Each test uses the public functions only.

use super::symlink_confinement_regression_tests::{
    EntrySwapAction, SimulatedDirectoryEntryFileSystem,
};
use super::*;
use alloc::{format, string::String};
use file_system::{Kind as EntryKind, Permissions};
use io_error::Kind;
use users::{GroupIdentifier, UserIdentifier};

/// Neither the owner of an entry nor a member of its group.
const STRANGER: UserIdentifier = UserIdentifier::new(1004);
/// The confinement root of the tests.
const GUEST: &str = "/volume/guest";
const MAXIMUM_PATH_LENGTH: usize = 4096;

struct Fixture {
    task: TaskIdentifier,
    vfs: &'static VirtualFileSystem,
    simulated: Option<SimulatedDirectoryEntryFileSystem>,
}

/// How a test gives a path to the file system.
#[derive(Clone, Copy, Debug)]
enum Lookup {
    /// An absolute path.
    Absolute,
    /// A path relative to the root of the namespace.
    Namespace,
    /// A path relative to `GUEST`, which each lookup validates again.
    Beneath,
    /// A path relative to an open directory.
    Pinned,
}

const LOOKUPS: [Lookup; 4] = [
    Lookup::Absolute,
    Lookup::Namespace,
    Lookup::Beneath,
    Lookup::Pinned,
];

impl Lookup {
    fn is_confined(self) -> bool {
        matches!(self, Self::Beneath | Self::Pinned)
    }
}

impl Fixture {
    /// Each directory has an entry `is_<name>`, so a test can identify it:
    ///
    /// ```text
    /// /                 is_root
    /// /volume           is_volume, outside/
    /// /volume/guest     is_guest, file, a/b/c/
    /// /volume/guest/mounted   is_mounted, deep/ (a second volume)
    /// ```
    async fn new(simulated: bool) -> Self {
        let (task, vfs) = initialize().await;
        let users = vfs.users_manager();
        let group = GroupIdentifier::new(3000);
        users.add_group(group, "everyone", &[]).unwrap();
        users.add_user(STRANGER, "stranger", group, "/").unwrap();
        vfs.create_directory(task, &"/volume").await.unwrap();
        let simulated = if simulated {
            let backend = SimulatedDirectoryEntryFileSystem::new();
            vfs.mount_file_system(backend, "/volume", task)
                .await
                .unwrap();
            Some(backend)
        } else {
            mount_test_filesystem(vfs, task, "/volume").await;
            None
        };
        let fixture = Self {
            task,
            vfs,
            simulated,
        };
        for (path, name) in [("/", "root"), ("/volume", "volume")] {
            fixture.set_mode(path, 0o777).await;
            fixture.mark(path, name).await;
        }
        for (path, name) in [
            ("/volume/outside", "outside"),
            (GUEST, "guest"),
            ("/volume/guest/a", "a"),
            ("/volume/guest/a/b", "b"),
            ("/volume/guest/a/b/c", "c"),
        ] {
            fixture.create_directory(path, name).await;
        }
        fixture.create_file("/volume/guest/file").await;
        vfs.create_directory(task, &"/volume/guest/mounted")
            .await
            .unwrap();
        mount_test_filesystem(vfs, task, "/volume/guest/mounted").await;
        fixture.set_mode("/volume/guest/mounted", 0o777).await;
        fixture.mark("/volume/guest/mounted", "mounted").await;
        fixture
            .create_directory("/volume/guest/mounted/deep", "deep")
            .await;
        fixture
    }

    async fn each() -> [Self; 2] {
        [Self::new(false).await, Self::new(true).await]
    }

    fn backend(&self) -> &'static str {
        if self.simulated.is_some() {
            "open directories"
        } else {
            "paths"
        }
    }

    fn act_as(&self, user: UserIdentifier) {
        self.vfs.task_manager().set_user(self.task, user).unwrap();
    }

    async fn set_mode(&self, path: &str, mode: u16) {
        self.act_as(UserIdentifier::ROOT);
        self.vfs
            .set_permissions(self.task, path, Permissions::from_octal(mode).unwrap())
            .await
            .unwrap();
    }

    async fn create_file(&self, path: &str) {
        let flags = Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None);
        self.vfs
            .open(&path, flags, self.task)
            .await
            .map(drop)
            .unwrap();
    }

    async fn mark(&self, path: &str, name: &str) {
        self.create_file(&format!("{}/is_{name}", path.trim_end_matches('/')))
            .await;
    }

    async fn create_directory(&self, path: &str, name: &str) {
        self.vfs.create_directory(self.task, &path).await.unwrap();
        self.set_mode(path, 0o777).await;
        self.mark(path, name).await;
    }

    /// Create a link with exactly this target. The VFS changes an absolute target for a
    /// backend with native links, so the simulated volume gets the target directly.
    async fn link(&self, target: &str, path: &str) {
        match self.simulated {
            Some(backend) if !path.starts_with("/volume/guest/mounted/") => {
                let (parent, name) = path.rsplit_once('/').unwrap();
                let parent = parent.strip_prefix("/volume").unwrap();
                let parent = backend.find(Path::new(parent)).unwrap();
                backend.populate_symlink(parent, name, target).unwrap();
            }
            _ => self
                .vfs
                .create_symlink(self.task, Path::new(target), Path::new(path))
                .await
                .unwrap(),
        }
    }

    /// Open the directory `path`, relative to `GUEST`, and return its name.
    async fn identify(&self, lookup: Lookup, path: &str) -> Result<String, Kind> {
        let absolute = format!("{GUEST}/{path}");
        let mut names = Vec::new();
        match lookup {
            Lookup::Absolute | Lookup::Beneath => {
                let mut directory = if lookup.is_confined() {
                    let root = Path::new(GUEST);
                    self.vfs
                        .open_directory_beneath(self.task, &path, root)
                        .await?
                } else {
                    self.vfs
                        .open_directory(self.task, &absolute.as_str())
                        .await?
                };
                while let Some(entry) = directory.read().await? {
                    names.push(entry.name);
                }
            }
            Lookup::Namespace | Lookup::Pinned => {
                let (root, path) = if lookup.is_confined() {
                    let pinned = self.vfs.pin_directory(self.task, Path::new(GUEST)).await?;
                    (pinned, path)
                } else {
                    let root = virtual_file_system::DirectoryCapability::namespace(self.vfs);
                    (root, &absolute[1..])
                };
                let mut directory = root.open_directory(self.task, Path::new(path)).await?;
                while let Some(entry) = directory.read()? {
                    names.push(entry.name);
                }
            }
        }
        let name = names.iter().find_map(|name| name.strip_prefix("is_"));
        Ok(String::from(name.expect("the directory has a marker")))
    }

    async fn check(&self, lookup: Lookup, path: &str, expected: Result<&str, Kind>) {
        // The walk of a canonical path is a different code path from the walk of a path
        // with a `.` component. The two must agree.
        for path in [String::from(path), format!("./{path}")] {
            assert_eq!(
                self.identify(lookup, &path).await.as_deref(),
                expected.as_ref().map(|name| *name),
                "{lookup:?} of {path} with {}",
                self.backend()
            );
        }
    }

    /// Check a path that gives the same directory with and without a confinement root.
    async fn check_each(&self, path: &str, expected: Result<&str, Kind>) {
        for lookup in LOOKUPS {
            self.check(lookup, path, expected).await;
        }
    }

    /// Check a path that leaves `GUEST`: only a lookup without confinement follows it.
    async fn check_escape(&self, path: &str, expected: Result<&str, Kind>) {
        for lookup in LOOKUPS {
            let expected = if lookup.is_confined() {
                Err(Kind::PathEscapesRoot)
            } else {
                expected
            };
            self.check(lookup, path, expected).await;
        }
    }

    /// Check a path that goes through the mount in `GUEST`. An open directory can move, so
    /// the mount table cannot tell which mounts are below it: the walk refuses each one.
    async fn check_mount(&self, path: &str, expected: Result<&str, Kind>) {
        for lookup in LOOKUPS {
            let refused = matches!(lookup, Lookup::Pinned) && self.simulated.is_some();
            let expected = if refused {
                Err(Kind::PathEscapesRoot)
            } else {
                expected
            };
            self.check(lookup, path, expected).await;
        }
    }

    async fn statistics(&self, root: Option<&str>, path: &str, follow: bool) -> Result<(), Kind> {
        match root {
            Some(root) => {
                let root = Path::new(root);
                self.vfs
                    .get_statistics_beneath(self.task, &path, follow, root)
                    .await
            }
            None => self.vfs.get_statistics_for_task(self.task, &path).await,
        }
        .map(drop)
    }

    /// The result of each operation that walks to `path`, below `root` or absolute. The
    /// operations change something only if the walk is successful.
    async fn operations(&self, root: Option<&str>, path: &str) -> Vec<(&'static str, Kind)> {
        let (task, vfs) = (self.task, self.vfs);
        let read = Flags::from(AccessFlags::Read);
        let create = Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None);
        let entry = Path::new(path);
        let mut buffer = [0; 64];
        let results = if let Some(root) = root {
            let root = Path::new(root);
            let other = Path::new("file");
            vec![
                (
                    "open",
                    vfs.open_beneath(&path, read, task, root).await.map(drop),
                ),
                (
                    "create",
                    vfs.open_beneath(&path, create, task, root).await.map(drop),
                ),
                (
                    "list",
                    vfs.open_directory_beneath(task, &path, root)
                        .await
                        .map(drop),
                ),
                (
                    "create directory",
                    vfs.create_directory_beneath(task, &path, root).await,
                ),
                ("remove", vfs.remove_beneath(task, entry, root).await),
                (
                    "rename from",
                    vfs.rename_beneath(task, &path, &"new", root, root).await,
                ),
                (
                    "rename to",
                    vfs.rename_beneath(task, &other, &path, root, root).await,
                ),
                (
                    "link from",
                    vfs.link_beneath(task, &path, true, &"new", root, root)
                        .await,
                ),
                (
                    "link to",
                    vfs.link_beneath(task, &other, true, &path, root, root)
                        .await,
                ),
                (
                    "create link",
                    vfs.create_symlink_beneath(task, other, entry, root).await,
                ),
                (
                    "read link",
                    vfs.read_symlink_beneath(task, entry, &mut buffer, root)
                        .await
                        .map(drop),
                ),
                (
                    "set times",
                    vfs.set_times_beneath(task, &path, true, root, None, None)
                        .await,
                ),
                (
                    "statistics",
                    self.statistics(Some(root.as_str()), path, true).await,
                ),
                (
                    "link statistics",
                    self.statistics(Some(root.as_str()), path, false).await,
                ),
            ]
        } else {
            let other = Path::new("/volume/guest/file");
            let new = Path::new("/volume/guest/new");
            vec![
                ("open", vfs.open(&path, read, task).await.map(drop)),
                ("create", vfs.open(&path, create, task).await.map(drop)),
                (
                    "check create",
                    vfs.check_create_file_access(task, &path).await,
                ),
                ("list", vfs.open_directory(task, &path).await.map(drop)),
                ("create directory", vfs.create_directory(task, &path).await),
                ("remove", vfs.remove(task, path).await),
                ("rename from", vfs.rename(task, &path, &new).await),
                ("rename to", vfs.rename(task, &other, &path).await),
                ("link from", vfs.link(task, &path, true, &new).await),
                ("link to", vfs.link(task, &other, true, &path).await),
                ("create link", vfs.create_symlink(task, other, entry).await),
                (
                    "read link",
                    vfs.read_symlink(task, entry, &mut buffer).await.map(drop),
                ),
                (
                    "set permissions",
                    vfs.set_permissions(task, path, Permissions::ALL_FULL).await,
                ),
                (
                    "set ownership",
                    vfs.set_ownership(task, path, None, None).await,
                ),
                (
                    "resolve root",
                    vfs.resolve_directory_root(task, path).await.map(drop),
                ),
                ("pin", vfs.pin_directory(task, entry).await.map(drop)),
                ("statistics", self.statistics(None, path, true).await),
                (
                    "link statistics",
                    vfs.open_with_lookup(&path, read, task, false)
                        .await
                        .map(drop),
                ),
            ]
        };
        results
            .into_iter()
            .map(|(name, result)| (name, result.expect_err(name)))
            .collect()
    }

    async fn check_operations(&self, path: &str, expected: Kind) {
        let absolute = format!("{GUEST}/{path}");
        for (root, path) in [(None, absolute.as_str()), (Some(GUEST), path)] {
            for (operation, error) in self.operations(root, path).await {
                assert_eq!(
                    error,
                    expected,
                    "{operation} of {path} below {root:?} with {}",
                    self.backend()
                );
            }
        }
    }
}

#[task::test]
async fn each_operation_needs_search_permission_on_each_component() {
    for fixture in Fixture::each().await {
        fixture.link("a/b", "/volume/guest/to_b").await;
        for denied in [
            "/volume/guest/a",
            "/volume/guest/a/b",
            "/volume/guest/a/b/c",
        ] {
            // Each right except search.
            fixture.set_mode(denied, 0o666).await;
            fixture.act_as(STRANGER);
            for path in [
                "a/b/c/is_c",
                // The denial hides that the entry does not exist.
                "a/b/c/missing",
                "./a/b/c/is_c",
                "a//b/./c/is_c",
                "to_b/c/is_c",
                "mounted/../a/b/c/is_c",
            ] {
                fixture.check_operations(path, Kind::PermissionDenied).await;
            }
            fixture.set_mode(denied, 0o777).await;
        }
    }
}

#[task::test]
async fn the_ancestors_of_a_root_need_search_permission() {
    for fixture in Fixture::each().await {
        for denied in ["/", "/volume", GUEST] {
            fixture.set_mode(denied, 0o666).await;
            fixture.act_as(STRANGER);
            fixture
                .check_operations("a/b/c/is_c", Kind::PermissionDenied)
                .await;
            // The root itself needs search permission only for a lookup of its entries.
            let expected = if denied == GUEST {
                Ok(())
            } else {
                Err(Kind::PermissionDenied)
            };
            assert_eq!(fixture.statistics(Some(GUEST), ".", true).await, expected);
            assert_eq!(fixture.statistics(None, GUEST, true).await, expected);
            fixture.set_mode(denied, 0o777).await;
        }
    }
}

#[task::test]
async fn parent_needs_search_permission_and_dot_does_not() {
    for fixture in Fixture::each().await {
        for directory in ["a", "mounted"] {
            let absolute = format!("{GUEST}/{directory}");
            fixture.set_mode(&absolute, 0o666).await;
            fixture.act_as(STRANGER);
            for root in [None, Some(GUEST)] {
                for (suffix, expected) in [
                    ("", Ok(())),
                    ("/.", Ok(())),
                    ("/..", Err(Kind::PermissionDenied)),
                    ("/../file", Err(Kind::PermissionDenied)),
                    ("/missing", Err(Kind::PermissionDenied)),
                ] {
                    let path = match root {
                        Some(_) => format!("{directory}{suffix}"),
                        None => format!("{absolute}{suffix}"),
                    };
                    assert_eq!(
                        fixture.statistics(root, &path, true).await,
                        expected,
                        "{path} with {}",
                        fixture.backend()
                    );
                }
            }
            fixture.set_mode(&absolute, 0o777).await;
        }
    }
}

#[task::test]
async fn parent_stays_in_the_root_and_crosses_mounts() {
    for fixture in Fixture::each().await {
        for (path, expected) in [
            (".", "guest"),
            ("a/..", "guest"),
            ("a/b/c/../..", "a"),
            ("a/b/../../a/b", "b"),
            ("a//b///c/./", "c"),
        ] {
            fixture.check_each(path, Ok(expected)).await;
        }
        for (path, expected) in [
            ("..", "volume"),
            ("a/../..", "volume"),
            ("../guest", "guest"),
            ("../outside", "outside"),
            ("a/b/../../../outside", "outside"),
            // The parent of the root is the root.
            ("../../..", "root"),
            ("../../../../volume/guest/a", "a"),
        ] {
            fixture.check_escape(path, Ok(expected)).await;
        }
        for (path, expected) in [
            ("mounted", "mounted"),
            ("mounted/deep", "deep"),
            ("mounted/deep/..", "mounted"),
            ("mounted/..", "guest"),
            ("mounted/deep/../../a", "a"),
        ] {
            fixture.check_mount(path, Ok(expected)).await;
        }
        for (path, expected) in [
            ("mounted/../..", "volume"),
            ("mounted/deep/../../../outside", "outside"),
        ] {
            fixture.check_escape(path, Ok(expected)).await;
        }
    }
}

#[task::test]
async fn a_component_before_the_last_must_be_a_directory() {
    for fixture in Fixture::each().await {
        for path in ["file/..", "file/.", "file/is_a", "file/../a"] {
            fixture.check_each(path, Err(Kind::NotADirectory)).await;
        }
        for path in ["missing/..", "missing/.", "missing/is_a", "a/missing/../b"] {
            fixture.check_each(path, Err(Kind::NotFound)).await;
        }
        // A `/` at the end needs a directory, also where the walk does not follow a link.
        fixture.link("a", "/volume/guest/to_a").await;
        for (path, follow, expected) in [
            ("file/", true, Err(Kind::NotADirectory)),
            ("missing/", true, Err(Kind::NotFound)),
            ("a/", true, Ok(())),
            ("to_a/", true, Ok(())),
            ("to_a/", false, Err(Kind::NotADirectory)),
            ("to_a/.", false, Ok(())),
        ] {
            assert_eq!(
                fixture.statistics(Some(GUEST), path, follow).await,
                expected,
                "{path}"
            );
        }
        for path in ["file/new", "missing/new"] {
            let expected = if path.starts_with("file") {
                Kind::NotADirectory
            } else {
                Kind::NotFound
            };
            fixture.check_operations(path, expected).await;
        }
    }
}

#[task::test]
async fn only_a_creation_accepts_an_absent_last_entry() {
    for fixture in Fixture::each().await {
        // A component follows, so no operation creates the entry.
        for path in ["a/missing/.", "a/missing/..", "a/missing/file"] {
            fixture.check_operations(path, Kind::NotFound).await;
        }
        // The walk refuses the entry before the operation needs a write permission.
        fixture.set_mode("/volume/guest/a", 0o555).await;
        fixture.act_as(STRANGER);
        for (root, path) in [
            (None, "/volume/guest/a/missing"),
            (Some(GUEST), "a/missing"),
            (Some(GUEST), "./a/missing"),
        ] {
            for (operation, error) in fixture.operations(root, path).await {
                let expected = match operation {
                    "create" | "check create" | "create directory" | "create link"
                    | "rename to" | "link to" => Kind::PermissionDenied,
                    _ => Kind::NotFound,
                };
                assert_eq!(
                    error,
                    expected,
                    "{operation} of {path} below {root:?} with {}",
                    fixture.backend()
                );
            }
        }
    }
}

#[task::test]
async fn a_link_never_leaves_the_root() {
    for fixture in Fixture::each().await {
        for (target, path) in [
            ("a", "to_a"),
            ("a/b", "to_b"),
            (".", "dot"),
            ("..", "a/up"),
            ("../../outside", "a/out"),
            ("/volume/guest/a", "absolute_a"),
            ("/", "absolute_root"),
            ("absolute_a", "chain"),
            ("mounted/deep", "into_mount"),
            ("../a", "mounted/back"),
            ("../../outside", "mounted/leave"),
            ("/volume/guest/mounted/deep", "mounted/absolute"),
            ("missing", "dangling"),
            ("../missing", "dangling_out"),
        ] {
            fixture.link(target, &format!("{GUEST}/{path}")).await;
        }
        for (path, expected) in [
            ("to_a", Ok("a")),
            ("to_a/b", Ok("b")),
            // The parent of the target, not of the link.
            ("to_b/..", Ok("a")),
            ("dot/dot/a", Ok("a")),
            ("a/up", Ok("guest")),
            ("a/up/a/b", Ok("b")),
            ("dangling", Err(Kind::NotFound)),
            ("dangling/a", Err(Kind::NotFound)),
        ] {
            fixture.check_each(path, expected).await;
        }
        for (path, expected) in [
            ("a/out", Ok("outside")),
            ("a/out/../guest", Ok("guest")),
            ("a/up/..", Ok("volume")),
            // An absolute target starts at the root of the namespace. A confined walk
            // refuses it, also if it names an entry below its root.
            ("absolute_a", Ok("a")),
            ("absolute_a/b", Ok("b")),
            ("absolute_root", Ok("root")),
            ("absolute_root/volume/outside", Ok("outside")),
            ("chain/b", Ok("b")),
            ("mounted/leave", Ok("outside")),
            ("mounted/absolute", Ok("deep")),
            ("dangling_out", Err(Kind::NotFound)),
        ] {
            fixture.check_escape(path, expected).await;
        }
        for (path, expected) in [
            ("into_mount", Ok("deep")),
            ("into_mount/..", Ok("mounted")),
            ("mounted/back/b", Ok("b")),
        ] {
            fixture.check_mount(path, expected).await;
        }
        // A walk that does not follow the last link does not read its target.
        for path in ["a/out", "absolute_a", "absolute_root", "dangling_out"] {
            let statistics = fixture
                .vfs
                .get_statistics_beneath(fixture.task, &path, false, Path::new(GUEST))
                .await
                .unwrap();
            assert_eq!(statistics.kind, EntryKind::SymbolicLink, "{path}");
        }
        // A create follows the last link, and has the same limit.
        let create = Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None);
        let root = Path::new(GUEST);
        for path in ["dangling_out", "./dangling_out", "a/out/new"] {
            let result = fixture
                .vfs
                .open_beneath(&path, create, fixture.task, root)
                .await;
            assert_eq!(result.err(), Some(Kind::PathEscapesRoot), "{path}");
        }
        assert_eq!(
            fixture.statistics(None, "/volume/missing", true).await,
            Err(Kind::NotFound)
        );
    }
}

#[task::test]
async fn a_new_entry_goes_to_the_directory_of_the_walk() {
    for fixture in Fixture::each().await {
        let (task, vfs, root) = (fixture.task, fixture.vfs, Path::new(GUEST));
        fixture.link("a/b", "/volume/guest/to_b").await;
        fixture.link("a/from_link", "/volume/guest/dangling").await;
        for (index, (path, parent)) in [
            ("a/", "a"),
            ("./a/", "a"),
            ("to_b/", "a/b"),
            ("to_b/../", "a"),
            ("mounted/", "mounted"),
            ("mounted/deep/../../a/", "a"),
        ]
        .into_iter()
        .enumerate()
        {
            for confined in [false, true] {
                let name = format!("new_{index}_{confined}");
                if confined {
                    vfs.create_directory_beneath(task, &format!("{path}{name}").as_str(), root)
                        .await
                        .unwrap();
                } else {
                    vfs.create_directory(task, &format!("{GUEST}/{path}{name}").as_str())
                        .await
                        .unwrap();
                }
                let created = format!("{GUEST}/{parent}/{name}");
                assert_eq!(fixture.statistics(None, &created, true).await, Ok(()));
            }
        }
        let create = Flags::new(AccessFlags::Write, Some(CreateFlags::Create), None);
        vfs.open_beneath(&"dangling", create, task, root)
            .await
            .map(drop)
            .unwrap();
        let created = format!("{GUEST}/a/from_link");
        assert_eq!(fixture.statistics(None, &created, true).await, Ok(()));
    }
}

#[task::test]
async fn a_walk_follows_at_most_40_links_in_total() {
    for fixture in Fixture::each().await {
        fixture.link("a", "/volume/guest/link_1").await;
        for index in 2..=41 {
            let target = format!("link_{}", index - 1);
            fixture
                .link(&target, &format!("{GUEST}/link_{index}"))
                .await;
        }
        fixture.link("loop", "/volume/guest/loop").await;
        fixture.link("pair_2", "/volume/guest/pair_1").await;
        fixture.link("pair_1", "/volume/guest/pair_2").await;
        for (path, expected) in [
            ("link_40", Ok("a")),
            ("link_40/b", Ok("b")),
            ("link_41", Err(Kind::SymlinkLoop)),
            ("link_41/b", Err(Kind::SymlinkLoop)),
            // The limit is for the full path, not for each component.
            ("link_20/../link_20/b", Ok("b")),
            ("link_20/../link_21/b", Err(Kind::SymlinkLoop)),
            ("loop", Err(Kind::SymlinkLoop)),
            ("loop/b", Err(Kind::SymlinkLoop)),
            ("pair_1", Err(Kind::SymlinkLoop)),
        ] {
            fixture.check_each(path, expected).await;
        }
        for path in ["loop", "link_41"] {
            assert_eq!(fixture.statistics(Some(GUEST), path, false).await, Ok(()));
        }
    }
}

#[task::test]
async fn a_too_long_path_is_refused_before_the_backend_sees_it() {
    for fixture in Fixture::each().await {
        // Fill with `./`, so that only the length of the path is special.
        let fill = |prefix: &str, suffix: &str, length: usize| {
            let count = length - prefix.len() - suffix.len();
            let fill = "./".repeat(count / 2);
            format!("{prefix}{fill}{}{suffix}", "/".repeat(count % 2))
        };
        let prefix = "/volume/guest/";
        let longest = fill(prefix, "file", MAXIMUM_PATH_LENGTH);
        assert_eq!(longest.len(), MAXIMUM_PATH_LENGTH);
        assert_eq!(fixture.statistics(None, &longest, true).await, Ok(()));
        let confined = &longest[prefix.len()..];
        assert_eq!(
            fixture.statistics(Some(GUEST), confined, true).await,
            Ok(())
        );
        let longer = fill(prefix, "file", MAXIMUM_PATH_LENGTH + 1);
        fixture
            .check_operations(&longer[prefix.len()..], Kind::InvalidPath)
            .await;

        // A target makes the path longer: `/volume/l/<name>` becomes `/volume/dir/<name>`.
        fixture.create_directory("/volume/dir", "dir").await;
        fixture.link("dir", "/volume/l").await;
        let resolved = "/volume/dir/".len();
        for (length, expected) in [
            // The last component is one byte too long only with its separator.
            (MAXIMUM_PATH_LENGTH + 1, Kind::InvalidPath),
            (MAXIMUM_PATH_LENGTH + 2, Kind::NameTooLong),
        ] {
            let name = "n".repeat(length - resolved);
            for path in [format!("/volume/l/{name}"), format!("//volume/l/{name}")] {
                if path.len() > MAXIMUM_PATH_LENGTH {
                    continue;
                }
                assert_eq!(
                    fixture.statistics(None, &path, true).await,
                    Err(expected),
                    "length {length}"
                );
            }
        }
        // The check of the directory comes first.
        fixture.set_mode("/volume/dir", 0o666).await;
        fixture.act_as(STRANGER);
        let name = "n".repeat(MAXIMUM_PATH_LENGTH + 1 - resolved);
        assert_eq!(
            fixture
                .statistics(None, &format!("/volume/l/{name}"), true)
                .await,
            Err(Kind::PermissionDenied)
        );
    }
}

#[task::test]
async fn a_root_is_a_canonical_path_without_links() {
    for fixture in Fixture::each().await {
        fixture.link("a", "/volume/guest/to_a").await;
        let long = format!("/{}", "n".repeat(MAXIMUM_PATH_LENGTH));
        for (root, expected) in [
            ("/", Ok(())),
            ("/volume", Ok(())),
            (GUEST, Ok(())),
            ("/volume/guest/a/b", Ok(())),
            ("/volume/guest/mounted", Ok(())),
            ("/volume/guest/mounted/deep", Ok(())),
            ("", Err(Kind::InvalidPath)),
            ("volume/guest", Err(Kind::InvalidPath)),
            ("/volume/guest/", Err(Kind::InvalidPath)),
            ("/volume//guest", Err(Kind::InvalidPath)),
            ("/volume/./guest", Err(Kind::InvalidPath)),
            ("/volume/guest/..", Err(Kind::InvalidPath)),
            ("/volume/guest/../guest", Err(Kind::InvalidPath)),
            (long.as_str(), Err(Kind::InvalidPath)),
            ("/volume/missing", Err(Kind::NotFound)),
            ("/volume/missing/a", Err(Kind::NotFound)),
            ("/volume/guest/file", Err(Kind::NotADirectory)),
            ("/volume/guest/file/a", Err(Kind::NotADirectory)),
            ("/volume/guest/to_a", Err(Kind::PathEscapesRoot)),
            ("/volume/guest/to_a/b", Err(Kind::PathEscapesRoot)),
        ] {
            assert_eq!(
                fixture.statistics(Some(root), ".", true).await,
                expected,
                "root {root} with {}",
                fixture.backend()
            );
            // The parent of the root, and an absolute path, stay out of reach.
            for path in ["..", "../a", "/volume", "/"] {
                let expected = if path.starts_with('/') {
                    Err(Kind::PathEscapesRoot)
                } else {
                    expected.and(Err(Kind::PathEscapesRoot))
                };
                assert_eq!(
                    fixture.statistics(Some(root), path, true).await,
                    expected,
                    "{path} below {root} with {}",
                    fixture.backend()
                );
            }
        }
    }
}

#[task::test]
async fn a_confined_walk_does_not_enter_a_mount_without_the_guarantee() {
    for fixture in Fixture::each().await {
        let path = format!("{GUEST}/unconfined");
        fixture
            .vfs
            .create_directory(fixture.task, &path.as_str())
            .await
            .unwrap();
        // This backend panics on each operation, so the walk must refuse it first.
        fixture
            .vfs
            .mount_file_system(file_system::DummyFileSystem, path.as_str(), fixture.task)
            .await
            .unwrap();
        fixture
            .link("unconfined", "/volume/guest/to_unconfined")
            .await;
        for path in [
            "unconfined",
            "./unconfined",
            "a/../unconfined/a",
            "to_unconfined",
        ] {
            fixture
                .check(Lookup::Beneath, path, Err(Kind::PathEscapesRoot))
                .await;
            fixture
                .check(Lookup::Pinned, path, Err(Kind::PathEscapesRoot))
                .await;
        }
    }
}

#[task::test]
async fn a_link_with_an_invalid_target_is_corrupt() {
    let fixture = Fixture::new(true).await;
    let long = "n".repeat(MAXIMUM_PATH_LENGTH + 1);
    for (index, target) in ["", "a\0b", "a/", long.as_str()].into_iter().enumerate() {
        let name = format!("corrupt_{index}");
        fixture.link(target, &format!("{GUEST}/{name}")).await;
        fixture.check_each(&name, Err(Kind::CorruptData)).await;
        fixture
            .check_each(&format!("{name}/a"), Err(Kind::CorruptData))
            .await;
        assert_eq!(fixture.statistics(Some(GUEST), &name, false).await, Ok(()));
        // The check of a root refuses each link before it reads the target.
        assert_eq!(
            fixture
                .statistics(Some(&format!("{GUEST}/{name}")), ".", true)
                .await,
            Err(Kind::PathEscapesRoot)
        );
    }
    // The walk counts a link before it reads the target.
    fixture.link("corrupt_0", "/volume/guest/link_1").await;
    for index in 2..=40 {
        let target = format!("link_{}", index - 1);
        fixture
            .link(&target, &format!("{GUEST}/link_{index}"))
            .await;
    }
    fixture.check_each("link_39", Err(Kind::CorruptData)).await;
    fixture.check_each("link_40", Err(Kind::SymlinkLoop)).await;
}

#[task::test]
async fn an_entry_that_changes_during_the_walk_gives_an_error() {
    let fixture = Fixture::new(true).await;
    let backend = fixture.simulated.unwrap();
    let guest = backend.find(Path::new("/guest")).unwrap();
    let volume = backend.find(Path::new("/")).unwrap();

    let remove = |parent_inode| EntrySwapAction::Remove {
        parent_inode,
        name: String::from("victim"),
    };
    let replace = |parent_inode| EntrySwapAction::ReplaceEntryWithSymlink {
        parent_inode,
        name: String::from("victim"),
        symlink_target: String::from("missing"),
    };
    for (parent, root, path) in [
        (guest, GUEST, "victim/is_victim"),
        (guest, GUEST, "./victim/is_victim"),
        (guest, GUEST, "a/../victim/is_victim"),
        (volume, "/volume/victim", "is_victim"),
    ] {
        // The walk sees a link that names nothing. The check of a root follows no link.
        let link = if parent == volume {
            Kind::PathEscapesRoot
        } else {
            Kind::NotFound
        };
        for (action, after_attribute_check, expected) in [
            (remove(parent), false, Kind::NotFound),
            (replace(parent), false, link),
            // The entry is a directory when the walk reads its kind, and something else
            // when the walk opens it.
            (remove(parent), true, Kind::NotFound),
            (replace(parent), true, Kind::SymlinkLoop),
        ] {
            let directory = backend.populate_directory(parent, "victim").unwrap();
            backend
                .populate_file(directory, "is_victim", b"victim")
                .unwrap();
            assert_eq!(fixture.statistics(Some(root), path, true).await, Ok(()));
            backend.schedule_hook_on_entry_check("victim", action, after_attribute_check);
            assert_eq!(
                fixture.statistics(Some(root), path, true).await,
                Err(expected),
                "{path} below {root}, after the check: {after_attribute_check}"
            );
            backend.remove_child(parent, "victim");
        }
    }

    // The last entry goes away between the walk and the operation.
    for path in ["last", "./last"] {
        backend.populate_file(guest, "last", b"last").unwrap();
        backend.schedule_hook_on_entry_check(
            "last",
            EntrySwapAction::Remove {
                parent_inode: guest,
                name: String::from("last"),
            },
            true,
        );
        let result = fixture
            .vfs
            .open_beneath(
                &path,
                AccessFlags::Read.into(),
                fixture.task,
                Path::new(GUEST),
            )
            .await;
        assert_eq!(result.err(), Some(Kind::NotFound), "{path}");
    }
}

#[task::test]
async fn the_search_check_of_a_root_comes_before_the_escape() {
    for fixture in Fixture::each().await {
        fixture.act_as(UserIdentifier::ROOT);
        let pinned = fixture
            .vfs
            .pin_directory(fixture.task, Path::new(GUEST))
            .await
            .unwrap();
        fixture.set_mode(GUEST, 0o666).await;
        fixture.act_as(STRANGER);
        assert_eq!(
            fixture.statistics(Some(GUEST), "..", true).await,
            Err(Kind::PermissionDenied)
        );
        // An open root needs the search permission for each lookup, also of the root itself.
        for path in ["", ".", "..", "a"] {
            let result = pinned
                .get_statistics(fixture.task, Path::new(path), true)
                .await;
            assert_eq!(result.err(), Some(Kind::PermissionDenied), "{path}");
        }
    }
}

#[task::test]
async fn an_operation_after_a_parent_component_uses_the_open_parent() {
    for fixture in Fixture::each().await {
        let result = fixture
            .vfs
            .remove_beneath(fixture.task, Path::new("a/b/.."), Path::new(GUEST))
            .await;
        assert_eq!(result, Err(Kind::DirectoryNotEmpty));
    }
}

#[task::test]
async fn the_root_file_system_must_give_the_guarantee() {
    let tasks = Box::leak(Box::new(task::Manager::new()));
    let users = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let task = tasks.get_current_task_identifier().await;
    // This backend panics on each operation.
    let vfs = virtual_file_system::initialize(tasks, users, time, file_system::DummyFileSystem, 1)
        .unwrap();
    for root in ["/", "/a"] {
        let result = vfs
            .get_statistics_beneath(task, &".", true, Path::new(root))
            .await;
        assert_eq!(result.err(), Some(Kind::PathEscapesRoot), "{root}");
    }
}
