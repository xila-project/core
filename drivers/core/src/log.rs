//! `/devices/log`: the log ring buffer and the run-time levels.
//!
//! [`device::log`] describes the contract. [`mount`] gives the node to the
//! owner for reading and writing and to the `sudo` group for reading only, so
//! only the owner (`root`) changes a level or clears the ring.

use alloc::boxed::Box;
use device::log::{CLEAR, GET_LEVELS, LOG_PATH, SET_CONSOLE_LEVEL, SET_RING_LEVEL};
use file_system::{
    BaseOperations, CharacterDevice, Context, ControlCommand, ControlCommandIdentifier,
    MountOperations, Permission, Permissions, Size, Special,
};
use io_error::{Kind, Result};
use log::LevelFilter;
use log::ring::{self, Reader};
use shared::AnyByLayout;
use task::TaskIdentifier;
use users::names::SUDO_GROUP_IDENTIFIER;
use virtual_file_system::{ItemStatic, VirtualFileSystem};

/// The device of the log ring. Each open has its own position.
pub struct LogDevice;

/// Mounts [`LogDevice`] at [`LOG_PATH`]. The task that mounts it must be
/// `root`, which then owns the node.
pub async fn mount(virtual_file_system: &VirtualFileSystem, task: TaskIdentifier) -> Result<()> {
    virtual_file_system
        .mount_static_with_permissions(
            task,
            LOG_PATH,
            ItemStatic::CharacterDevice(&LogDevice),
            Permissions::new(
                Permission::READ_WRITE,
                Permission::Read,
                Permission::empty(),
                Special::NONE,
            ),
        )
        .await?;
    virtual_file_system
        .set_ownership(task, LOG_PATH, None, Some(SUDO_GROUP_IDENTIFIER))
        .await
}

fn level(value: u8) -> Result<LevelFilter> {
    LevelFilter::ALL
        .get(usize::from(value))
        .copied()
        .ok_or(Kind::InvalidArgument)
}

impl BaseOperations for LogDevice {
    fn open(&self, context: &mut Context) -> Result<()> {
        context.set_private_data(Box::new(ring::reader()));
        Ok(())
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        context.take_private_data_of_type::<Reader>();
        Ok(())
    }

    fn read(
        &self,
        context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| {
            let reader = context
                .get_private_data_mutable_of_type::<Reader>()
                .ok_or(Kind::InvalidArgument)?;
            Ok(ring::read(reader, buffer))
        })
    }

    fn write(
        &self,
        _context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        _: &[u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn control(
        &self,
        _context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> core::task::Poll<Result<()>> {
        file_system::ready(|| {
            match command {
                GET_LEVELS::IDENTIFIER => {
                    let levels = GET_LEVELS::cast_output(output)?;
                    levels.console = log::console_level() as u8;
                    levels.ring = log::ring_level() as u8;
                }
                SET_CONSOLE_LEVEL::IDENTIFIER => {
                    log::set_console_level(level(*SET_CONSOLE_LEVEL::cast_input(input)?)?);
                }
                SET_RING_LEVEL::IDENTIFIER => {
                    log::set_ring_level(level(*SET_RING_LEVEL::cast_input(input)?)?);
                }
                CLEAR::IDENTIFIER => ring::clear(),
                _ => return Err(Kind::Unsupported),
            }
            Ok(())
        })
    }

    fn clone_context(&self, context: &Context) -> Result<Context> {
        let reader = context
            .get_private_data_of_type::<Reader>()
            .ok_or(Kind::InvalidArgument)?;
        Ok(Context::new(Some(*reader)))
    }
}

impl MountOperations for LogDevice {}

impl CharacterDevice for LogDevice {}
