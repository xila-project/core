use alloc::{boxed::Box, string::String, vec::Vec};
use core::pin::Pin;
use file_system::PathOwned;
use task::{EnvironmentVariable, JoinHandle, SpawnerIdentifier, TaskIdentifier};
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::File;

use crate::{Error, Result, Standard};

const ELF: [u8; 4] = *b"\x7fELF";

/// Whether a file with this magic starts native code, which runs with full trust. The
/// policy does not come from the handler, so no handler can omit it.
pub(crate) fn is_native(magic: [u8; 4]) -> bool {
    #[cfg(feature = "native-stored-executables")]
    if magic == native_loader::StoredRecord::MAGIC {
        return true;
    }
    magic == ELF
}

/// Platform registration for a four-byte file magic. The context searches
/// registrations in order. Mounted executables continue to use their control command.
pub struct ExecutableFormat {
    magic: [u8; 4],
    handler: &'static dyn FormatHandler,
}

impl ExecutableFormat {
    pub const fn new(magic: [u8; 4], handler: &'static dyn FormatHandler) -> Self {
        Self { magic, handler }
    }
}

/// The directory that confines a launched program: the root of its paths.
pub struct RootDirectory {
    pub path: PathOwned,
    pub rights: u8,
}

impl RootDirectory {
    /// The rights `XILA_RIGHT_READ` and `XILA_RIGHT_WRITE` of the native ABI.
    pub const READ_WRITE: u8 = 3;
}

/// The user and group a launched program runs as, instead of its parent's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub user: UserIdentifier,
    pub group: GroupIdentifier,
}

/// The network rights a launch grants a native process: connecting (and sending
/// datagrams), listening (and binding) and resolving names. A launch grants none by
/// default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkRights(u8);

impl NetworkRights {
    /// No network: the default.
    pub const NONE: Self = Self(0);
    /// Open TCP connections and send UDP datagrams.
    pub const CONNECT: Self = Self(1);
    /// Listen for TCP connections and bind UDP sockets.
    pub const LISTEN: Self = Self(2);
    /// Resolve host names.
    pub const RESOLVE: Self = Self(4);
    /// Every right.
    pub const ALL: Self = Self(7);

    /// The rights in either set.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether every right of `other` is in this set.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The rights as the native ABI's `XILA_NETWORK_*` bits.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// The set from `XILA_NETWORK_*` bits, or `None` if an unknown bit is set.
    pub const fn from_bits(bits: u8) -> Option<Self> {
        if bits & !Self::ALL.0 == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }
}

impl core::ops::BitOr for NetworkRights {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        self.union(other)
    }
}

/// Optional parameters of a launch beyond the program's arguments and streams.
///
/// By default, a native program uses the paths of the shell: its root is the root
/// directory of the system, and the file permissions of its user are the only limit. Use
/// [`Launch::with_root`] to confine a program to one directory.
///
/// A handler applies the root only if its format supports one. It must
/// apply `environment` in every case and fail the launch if it cannot: an explicit
/// environment is a confinement request, so ignoring it would hand the program the
/// caller's whole environment (fail closed).
///
/// An `identity` is applied to mounted native executables. The launch of a registered
/// file format (WebAssembly, native images) with an identity is refused (fail closed),
/// except with the identity of a packaged service ([`UserIdentifier::is_service`]) and
/// a handler that [applies identities](FormatHandler::applies_identity).
///
/// `network` is denied by default: a program gets network authority only from an
/// explicit [`Launch::with_network`], and only formats with a socket interface apply
/// it (native executables, through `XilaStartup.network`). WebAssembly applications
/// get no sockets, so a grant has no effect on them.
#[non_exhaustive]
pub struct Launch {
    /// The program's whole environment, replacing the copy its task makes of the
    /// parent's. A later variable overrides an earlier one of the same name.
    pub environment: Option<Vec<EnvironmentVariable>>,
    /// The root of a native program (see [`Launch::with_root`]).
    #[cfg(feature = "native-executables")]
    pub(crate) root: Option<abi_application::RootGrant>,
    /// The user and group of the new task, replacing the ones it inherits from its
    /// parent. Deciding who may run a program as another user is the caller's job
    /// (see [`Launch::with_identity`]).
    pub identity: Option<Identity>,
    /// The network rights of the program. None by default (see [`Launch::with_network`]).
    pub network: NetworkRights,
    /// Join the terminal command after the program receives its identity.
    #[cfg(feature = "terminal_interrupt")]
    pub(crate) follow_interrupts: bool,
}

impl Default for Launch {
    fn default() -> Self {
        Self {
            environment: None,
            #[cfg(feature = "native-executables")]
            root: Some(abi_application::RootGrant::System {
                rights: RootDirectory::READ_WRITE,
            }),
            identity: None,
            network: NetworkRights::NONE,
            #[cfg(feature = "terminal_interrupt")]
            follow_interrupts: false,
        }
    }
}

impl Launch {
    /// Receive the parent's terminal interrupts after the identity grant.
    #[cfg(feature = "terminal_interrupt")]
    pub fn with_parent_interrupts(mut self) -> Self {
        self.follow_interrupts = true;
        self
    }

    /// Give the program this whole environment instead of a copy of its parent's.
    pub fn with_environment(mut self, environment: Vec<EnvironmentVariable>) -> Self {
        self.environment = Some(environment);
        self
    }

    /// Confine a native program to this directory. A native program that it starts gets the
    /// same directory or no files. A WebAssembly module or a built-in program that it starts
    /// does not: the permissions of the user are its only limit.
    ///
    /// The directory becomes the root of its paths, `HOME` and the first current directory.
    /// A path cannot leave it, also not through `..` or an absolute symbolic link. If the
    /// host cannot open the directory, the program does not start.
    pub fn with_root(self, root: RootDirectory) -> Self {
        #[cfg(feature = "native-executables")]
        let launch = Self {
            root: Some(abi_application::RootGrant::Path {
                path: root.path,
                rights: root.rights,
            }),
            ..self
        };
        // No other format has a root.
        #[cfg(not(feature = "native-executables"))]
        let (launch, _) = (self, root);
        launch
    }

    /// Run the program as `user` and `group` instead of the caller's identity.
    ///
    /// The identity is set on the new task before the program starts, and only on
    /// that task (and the tasks it starts): the caller's own identity never changes.
    /// The new task and all its descendants are marked as running with a granted
    /// identity, which they cannot clear (`task::Manager::is_identity_granted`), so
    /// runtimes for untrusted code can refuse to run under it.
    /// The execute permission is checked for `user`. The caller must have
    /// authorized the change itself, for example by authenticating an
    /// administrator, because this function grants it unconditionally.
    ///
    /// The program inherits `HOME` and `Current_directory` of the caller. Give the values
    /// of `user` with [`Self::with_environment`] if the caller has these variables.
    pub fn with_identity(mut self, user: UserIdentifier, group: GroupIdentifier) -> Self {
        self.identity = Some(Identity { user, group });
        self
    }

    /// Grant the program these network rights. Without this call it has no network.
    ///
    /// A native process that spawns a child can pass it a subset of these rights and
    /// never more. Deciding which programs may use the network is the caller's job:
    /// this function grants the rights unconditionally.
    pub fn with_network(mut self, rights: NetworkRights) -> Self {
        self.network = rights;
        self
    }
}

#[non_exhaustive]
pub struct FormatRequest {
    /// The already-opened executable file, positioned at the beginning.
    pub file: File<'static>,
    pub file_size: file_system::Size,
    pub name: String,
    pub parent: TaskIdentifier,
    pub spawner: Option<SpawnerIdentifier>,
    pub standard: Standard<'static>,
    pub arguments: Vec<String>,
    pub launch: Launch,
}

/// Start a registered file format and return the child's exit-status handle and task.
pub trait FormatHandler: Sync {
    /// Whether [`Self::launch`] gives `Launch::identity` to the new task before the
    /// program starts. A handler that returns `false` never gets an identity.
    fn applies_identity(&self) -> bool {
        false
    }

    fn launch(&self, request: FormatRequest) -> FormatLaunch<'_>;
}

pub type FormatLaunch<'a> =
    Pin<Box<dyn Future<Output = Result<(JoinHandle<isize>, TaskIdentifier)>> + 'a>>;

/// Whether `path` names a program of an installed package, which only root can
/// change: `/applications/bundles/<package>/executables/<program>`.
///
/// The owner and the mode of the file are not sufficient. A memory card has its own
/// metadata, so a card from another computer can hold a program that belongs to root.
#[cfg(all(feature = "native-executables", not(feature = "native-dev")))]
pub(crate) async fn is_installed(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: TaskIdentifier,
    path: &file_system::Path,
) -> Result<bool> {
    let mut names = path
        .as_str()
        .strip_prefix(file_system::Path::APPLICATION_BUNDLES.as_str())
        .unwrap_or_default()
        .split('/');
    // A hidden directory holds a package that is not completely installed.
    let visible =
        |name: Option<&str>| name.is_some_and(|name| !matches!(name.as_bytes(), [] | [b'.', ..]));
    Ok(names.next() == Some("")
        && visible(names.next())
        && names.next() == Some("executables")
        && visible(names.next())
        && names.next().is_none()
        && virtual_file_system
            .is_controlled_by_root(task, path)
            .await?)
}

/// Select the handler of a file format. `trusted` says that the kernel may run the
/// native code of the file.
pub(crate) fn find_format(
    formats: &[ExecutableFormat],
    magic: [u8; 4],
    setuid: bool,
    trusted: bool,
) -> Result<Option<&'static dyn FormatHandler>> {
    let handler = formats
        .iter()
        .find(|format| format.magic == magic)
        .map(|format| format.handler);
    if (is_native(magic) && (!trusted || handler.is_none())) || (handler.is_some() && setuid) {
        return Err(Error::PermissionDenied);
    }
    Ok(handler)
}
