//! `/devices/log`: the log ring buffer and the run-time levels.
//!
//! [`device::log`] describes the contract. [`mount`] gives the node to the
//! owner for reading and writing and to the `sudo` group for reading only, so
//! only the owner (`root`) changes a level or clears the ring.
//!
//! The `log_writer` feature adds the write side: `SET_SOURCE` binds an opening
//! to one source, and each line that it gets becomes a record.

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

#[cfg(feature = "log_writer")]
mod writer;
#[cfg(feature = "log_writer")]
use writer::Writer;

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
        #[cfg(feature = "log_writer")]
        if let Some(writer) = context.take_private_data_of_type::<Writer>() {
            writer.close();
        }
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

    #[cfg_attr(not(feature = "log_writer"), expect(unused_variables))]
    fn write(
        &self,
        context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| {
            #[cfg(feature = "log_writer")]
            if let Some(writer) = context.get_private_data_mutable_of_type::<Writer>() {
                return Ok(writer.write(buffer));
            }
            Err(Kind::Unsupported)
        })
    }

    #[cfg_attr(not(feature = "log_writer"), expect(unused_variables))]
    fn control(
        &self,
        context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> core::task::Poll<Result<()>> {
        file_system::ready(|| {
            // A program that is not root can have this opening.
            #[cfg(feature = "log_writer")]
            if context.get_private_data_of_type::<Writer>().is_some() {
                return Err(Kind::PermissionDenied);
            }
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
                #[cfg(feature = "log_writer")]
                device::log::SET_SOURCE::IDENTIFIER => {
                    let writer = Writer::new(device::log::SET_SOURCE::cast_input(input)?)?;
                    context.set_private_data(Box::new(writer));
                }
                _ => return Err(Kind::Unsupported),
            }
            Ok(())
        })
    }

    fn clone_context(&self, context: &Context) -> Result<Context> {
        #[cfg(feature = "log_writer")]
        if let Some(writer) = context.get_private_data_of_type::<Writer>() {
            return Ok(Context::new(Some(writer.duplicate())));
        }
        let reader = context
            .get_private_data_of_type::<Reader>()
            .ok_or(Kind::InvalidArgument)?;
        Ok(Context::new(Some(*reader)))
    }
}

impl MountOperations for LogDevice {}

impl CharacterDevice for LogDevice {}
