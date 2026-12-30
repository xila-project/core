#![allow(dead_code)]

use authentication::Context;
use core::{
    future::{Future, poll_fn},
    pin::Pin,
    task::{Context as PollContext, Poll},
};
use file_system::{
    CharacterDevice, DirectBaseOperations, DirectBlockDevice, DirectCharacterDevice,
    MountOperations, Size,
};
use std::sync::Mutex;
use virtual_file_system::{File, ItemStatic};

/// Mount `file_system` with `random` at `/devices/random/source`. With
/// `create_hierarchy`, create the default hierarchy first; otherwise remount a
/// disk that already has it.
pub async fn mount(
    file_system: little_fs::FileSystem,
    random: &'static dyn CharacterDevice,
    create_hierarchy: bool,
) -> Context<'static> {
    let task_manager = task::test_manager();
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let virtual_file_system = Box::leak(Box::new(
        virtual_file_system::initialize(task_manager, users_manager, time, file_system, 1).unwrap(),
    ));
    let task = task_manager.get_current_task_identifier().await;
    if create_hierarchy {
        virtual_file_system::hierarchy::create_default_hierarchy(virtual_file_system, task)
            .await
            .unwrap();
    } else {
        virtual_file_system
            .remove(task, &"/devices/random/source")
            .await
            .unwrap();
    }
    virtual_file_system
        .mount_static(
            task,
            &"/devices/random/source",
            ItemStatic::CharacterDevice(random),
        )
        .await
        .unwrap();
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
    let disk = little_fs::FileSystem::new(device, little_fs::Options::new(256)).unwrap();
    let boot = mount(disk, &testing_support::RandomDevice, false).await;
    authentication::load_all_users_and_groups(&boot)
        .await
        .unwrap();
    boot
}
