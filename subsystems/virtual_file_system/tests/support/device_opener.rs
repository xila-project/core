use super::initialize;
use core::task::{Context as TaskContext, Poll};
use file_system::{
    AccessFlags, BaseOperations, CharacterDevice, Context, MountOperations, PACKAGE_NAME_PREFIX,
    Permissions, Size,
};
use io_error::{Kind, Result};
use std::sync::Mutex;
use task::TaskIdentifier;
use users::{GroupIdentifier, UserIdentifier};
use virtual_file_system::{File, ItemStatic, VirtualFileSystem};

const PATH: &str = "/device";
const PLAIN: UserIdentifier = UserIdentifier::new(1000);
/// The device refuses a program with this name.
const REFUSED: &str = "refused";

/// Keep the user and the program of the last opening.
struct Device(Mutex<Option<(UserIdentifier, String)>>);

/// Do not use the program: each opening fails in `open`.
struct ClosedDevice;

macro_rules! implement_input_output {
    ($device:ty { $($open:tt)* }) => {
        impl BaseOperations for $device {
            $($open)*

            fn read(
                &self,
                _: &mut Context,
                _: &mut TaskContext<'_>,
                _: &mut [u8],
                _: Size,
            ) -> Poll<Result<usize>> {
                Poll::Ready(Ok(0))
            }

            fn write(
                &self,
                _: &mut Context,
                _: &mut TaskContext<'_>,
                buffer: &[u8],
                _: Size,
            ) -> Poll<Result<usize>> {
                Poll::Ready(Ok(buffer.len()))
            }

            fn clone_context(&self, _: &Context) -> Result<Context> {
                Ok(Context::new_empty())
            }
        }

        impl MountOperations for $device {}
    };
}

implement_input_output!(Device {});
implement_input_output!(ClosedDevice {
    fn open(&self, _: &mut Context) -> Result<()> {
        Err(Kind::ResourceBusy)
    }
});

impl CharacterDevice for Device {
    fn open_for(
        &self,
        _: &mut Context,
        user: UserIdentifier,
        program: &dyn Fn() -> Result<String>,
    ) -> Result<()> {
        let program = program()?;
        if program == REFUSED {
            return Err(Kind::PermissionDenied);
        }
        *self.0.lock().unwrap() = Some((user, program));
        Ok(())
    }
}

impl CharacterDevice for ClosedDevice {}

/// Mount `device` with a mode that lets each user write.
async fn mount(
    device: &'static dyn CharacterDevice,
) -> (TaskIdentifier, &'static VirtualFileSystem) {
    let (task, virtual_file_system) = initialize().await;
    // Each user can search the root directory.
    virtual_file_system
        .set_permissions(task, "/", Permissions::DIRECTORY_DEFAULT)
        .await
        .unwrap();
    virtual_file_system
        .mount_static_with_permissions(
            task,
            PATH,
            ItemStatic::CharacterDevice(device),
            Permissions::from_octal(0o622).unwrap(),
        )
        .await
        .unwrap();
    (task, virtual_file_system)
}

/// Open and close the device as `user`.
async fn open_as(
    virtual_file_system: &'static VirtualFileSystem,
    task: TaskIdentifier,
    user: UserIdentifier,
) -> Result<()> {
    virtual_file_system
        .task_manager()
        .set_user(task, user)
        .unwrap();
    File::open(virtual_file_system, task, PATH, AccessFlags::Write.into())
        .await?
        .close(virtual_file_system)
        .await
}

#[task::test]
async fn a_device_gets_the_user_and_the_program_that_open_it() {
    let device: &'static Device = Box::leak(Box::new(Device(Mutex::new(None))));
    let opener = || device.0.lock().unwrap().take();
    let (task, virtual_file_system) = mount(device).await;
    let task_manager = virtual_file_system.task_manager();
    let users_manager = virtual_file_system.users_manager();
    users_manager
        .add_user(PLAIN, "plain", GroupIdentifier::ROOT, "/")
        .unwrap();

    // A program has the name of its task.
    let name = task_manager.get_name(task).unwrap();
    open_as(virtual_file_system, task, PLAIN).await.unwrap();
    assert_eq!(opener(), Some((PLAIN, name)));

    // A runtime sets the name of the package that it verified.
    let package = [PACKAGE_NAME_PREFIX, "dev.example.clock"].concat();
    task_manager.set_name(task, package.clone()).unwrap();
    open_as(virtual_file_system, task, PLAIN).await.unwrap();
    assert_eq!(opener(), Some((PLAIN, package)));

    // The name of a service comes from its user, not from its task.
    let service = UserIdentifier::SERVICE_MINIMUM;
    users_manager
        .register_service(service, "service.dev.example.sensor", "/")
        .unwrap();
    open_as(virtual_file_system, task, service).await.unwrap();
    let package = [PACKAGE_NAME_PREFIX, "dev.example.sensor"].concat();
    assert_eq!(opener(), Some((service, package)));

    // A service without the prefix is not a package.
    let service = UserIdentifier::new(service.as_u16() + 1);
    users_manager
        .register_service(service, "sensor", "/")
        .unwrap();
    open_as(virtual_file_system, task, service).await.unwrap();
    assert_eq!(opener(), Some((service, "sensor".into())));

    // The device can refuse the opening.
    task_manager.set_name(task, REFUSED.into()).unwrap();
    assert_eq!(
        open_as(virtual_file_system, task, PLAIN).await,
        Err(Kind::PermissionDenied)
    );
    assert_eq!(opener(), None);
}

#[task::test]
async fn a_device_that_does_not_use_the_program_gets_open() {
    let (task, virtual_file_system) = mount(&ClosedDevice).await;
    assert_eq!(
        open_as(virtual_file_system, task, UserIdentifier::ROOT).await,
        Err(Kind::ResourceBusy)
    );
}
