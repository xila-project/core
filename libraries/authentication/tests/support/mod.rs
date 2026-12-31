#![allow(dead_code)]

use authentication::Context;
use core::{
    future::{Future, poll_fn},
    hash::{BuildHasher, Hasher},
    pin::Pin,
    task::{Context as PollContext, Poll},
};
use file_system::{
    CharacterDevice, DirectBaseOperations, DirectBlockDevice, DirectCharacterDevice, MemoryDevice,
    MountOperations, Size,
};
use std::{hash::RandomState, sync::Mutex};
use testing_support::{PowerCutDevice, check_each_power_cut};
use users::UserIdentifier;
use virtual_file_system::{Directory, File, ItemStatic};

const RANDOM_DEVICE: &str = "/devices/random/source";

/// Mount `file_system` with the default hierarchy, and `random` at
/// `/devices/random/source`.
pub async fn mount(
    file_system: little_fs::FileSystem,
    random: &'static dyn CharacterDevice,
) -> Context<'static> {
    let context = open(file_system, clock()).await;
    let (virtual_file_system, task) = (context.virtual_file_system, context.task);
    virtual_file_system::hierarchy::create_default_hierarchy(virtual_file_system, task)
        .await
        .unwrap();
    virtual_file_system
        .mount_static(task, &RANDOM_DEVICE, ItemStatic::CharacterDevice(random))
        .await
        .unwrap();
    context
}

fn clock() -> time::Manager<'static> {
    time::Manager::new(&testing_support::TimeDevice).unwrap()
}

/// Mount `device` again as it is. This writes nothing.
pub async fn restart(device: &'static dyn DirectBlockDevice) -> Context<'static> {
    let file_system = little_fs::FileSystem::new(device, little_fs::Options::new(256)).unwrap();
    open(file_system, clock()).await
}

/// Open `file_system` as it is, with the clock `time`.
pub async fn open(
    file_system: little_fs::FileSystem,
    time: time::Manager<'static>,
) -> Context<'static> {
    let task_manager = task::test_manager();
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(time));
    let virtual_file_system = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users_manager, time, file_system, 1).unwrap(),
    ));
    let task = task_manager.get_current_task_identifier().await;
    Context {
        virtual_file_system,
        task_manager,
        users_manager,
        task,
    }
}

/// Suspend the next salt read for one poll.
#[derive(Default)]
pub struct PausingRandomDevice(pub Mutex<bool>);

impl DirectBaseOperations for PausingRandomDevice {
    fn read(
        &self,
        context: &mut PollContext<'_>,
        buffer: &mut [u8],
        position: Size,
    ) -> Poll<io_error::Result<usize>> {
        if core::mem::take(&mut *self.0.lock().unwrap()) {
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        testing_support::RandomDevice.read(context, buffer, position)
    }

    fn write(
        &self,
        context: &mut PollContext<'_>,
        buffer: &[u8],
        position: Size,
    ) -> Poll<io_error::Result<usize>> {
        testing_support::RandomDevice.write(context, buffer, position)
    }
}

impl MountOperations for PausingRandomDevice {}
impl DirectCharacterDevice for PausingRandomDevice {}

pub async fn assert_pending<F: Future>(mut operation: Pin<&mut F>) {
    poll_fn(|context| {
        assert!(operation.as_mut().poll(context).is_pending());
        Poll::Ready(())
    })
    .await;
}

/// Another password for each call, without a device; `[..0]` is the empty one.
/// The tests give no constant as a password, because the code scan reports it.
pub fn new_password() -> String {
    let random = RandomState::new().build_hasher().finish();
    format!("{random:016x}")
}

pub async fn random_password(context: &Context<'_>) -> String {
    let mut bytes: [u8; 16] = core::array::from_fn(|index| index as u8);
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

pub async fn read(context: &Context<'_>, path: &str) -> String {
    let mut bytes = Vec::new();
    File::read_from_path(context.virtual_file_system, context.task, &path, &mut bytes)
        .await
        .unwrap();
    String::from_utf8(bytes).unwrap()
}

pub async fn exists(context: &Context<'_>, path: &str) -> bool {
    context
        .virtual_file_system
        .get_statistics(&path)
        .await
        .is_ok()
}

pub async fn write(context: &Context<'_>, path: &str, contents: impl AsRef<[u8]>) {
    File::write_to_path(
        context.virtual_file_system,
        context.task,
        path,
        contents.as_ref(),
    )
    .await
    .unwrap();
}

pub async fn remove(context: &Context<'_>, path: &str) {
    let virtual_file_system = context.virtual_file_system;
    virtual_file_system
        .remove(context.task, &path)
        .await
        .unwrap();
}

/// The names of the entries of a directory, in ascending order.
pub async fn names(context: &Context<'_>, path: &str) -> Vec<String> {
    let directory = Directory::open(context.virtual_file_system, context.task, path)
        .await
        .unwrap();
    let mut names: Vec<_> = directory
        .map(|entry| entry.name)
        .filter(|name| !matches!(name.as_str(), "." | ".."))
        .collect();
    names.sort();
    names
}

/// The path of the record of an account.
pub fn record_path(identifier: UserIdentifier) -> String {
    authentication::user::get_user_file_path(identifier)
}

/// The record of an account without `sudo`. The password hash is not valid.
pub fn record(identifier: u16, name: &str) -> String {
    format!(
        r#"{{"version":2,"identifier":{identifier},"name":"{name}","sudo":false,"home":"/users/{name}","hash":"h","salt":"s","state":null}}"#
    )
}

/// Reload every account into a fresh registry, as a reboot does.
pub async fn reload(context: &Context<'_>) -> &'static users::Manager {
    let users_manager: &'static users::Manager = Box::leak(Box::new(users::Manager::new()));
    authentication::load_all_users_and_groups(&Context {
        virtual_file_system: context.virtual_file_system,
        task_manager: context.task_manager,
        users_manager,
        task: context.task,
    })
    .await
    .unwrap();
    users_manager
}

/// Remount `device` and load every account, as a reboot does.
pub async fn remount(device: &'static dyn DirectBlockDevice) -> Context<'static> {
    let boot = restart(device).await;
    authentication::load_all_users_and_groups(&boot)
        .await
        .unwrap();
    boot
}

/// A formatted disk of 64 KiB with the default hierarchy. A file takes the place
/// of the random device, so that a restart has nothing to mount.
pub async fn disk() -> (&'static PowerCutDevice, Context<'static>) {
    let device = PowerCutDevice::new(vec![0xFF; 64 * 1024]);
    let file_system =
        little_fs::FileSystem::new_format(device, little_fs::Options::new(256)).unwrap();
    let context = mount(file_system, &testing_support::RandomDevice).await;
    let random = random_password(&context).await;
    remove(&context, RANDOM_DEVICE).await;
    write(&context, RANDOM_DEVICE, random).await;
    (device, context)
}

/// Cut the power at each write of `operation`, then restart and call `check`.
/// Its second argument tells if the power was cut. Without a cut, `check` must
/// refuse the state before the operation.
pub async fn check_each_cut(
    image: &[u8],
    operation: impl AsyncFn(&Context<'static>) -> authentication::Result<()>,
    check: impl AsyncFn(&Context<'static>, bool),
) {
    let operations = check_each_power_cut(
        image,
        async |device| {
            // The start before the operation writes nothing. `check` finds an
            // operation that failed without a cut.
            let _ = operation(&remount(device).await).await;
        },
        async |device, was_cut| check(&remount(device).await, was_cut).await,
    )
    .await;
    assert!(operations > 0);
}

/// A device that fails for a short time: one program or erase operation, then a
/// number of reads.
pub struct FailingDevice {
    pub memory: MemoryDevice<512>,
    pub failure: Mutex<Failure>,
}

#[derive(Default)]
pub struct Failure {
    /// Program and erase operations before the failing one. `None`: no failure.
    pub operations: Option<usize>,
    /// The failing operation changes the device.
    pub stores: bool,
    /// Reads that fail after it.
    pub reads: usize,
}

impl DirectBaseOperations for FailingDevice {
    fn read(
        &self,
        context: &mut PollContext<'_>,
        buffer: &mut [u8],
        position: Size,
    ) -> Poll<io_error::Result<usize>> {
        let mut failure = self.failure.lock().unwrap();
        if failure.operations.is_none() && failure.reads > 0 {
            failure.reads -= 1;
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        self.memory.read(context, buffer, position)
    }

    fn write(
        &self,
        context: &mut PollContext<'_>,
        buffer: &[u8],
        position: Size,
    ) -> Poll<io_error::Result<usize>> {
        let mut failure = self.failure.lock().unwrap();
        let fails = failure.operations == Some(0);
        failure.operations = failure.operations.and_then(|count| count.checked_sub(1));
        if fails && !failure.stores {
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        let result = self.memory.write(context, buffer, position);
        if fails {
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        result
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

impl MountOperations for FailingDevice {}
impl DirectBlockDevice for FailingDevice {}
