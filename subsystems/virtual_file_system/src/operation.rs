//! Borrowed operation state: dropping the future detaches device registrations.
use crate::{SynchronousFile, cooperative::transfer_units};
use core::{
    future::{Future, poll_fn},
    task::Poll,
};
use file_system::{ControlCommand, ControlCommandIdentifier, Operation, Size};
use io_error::Result;
use shared::AnyByLayout;

struct Guard<'operation, 'virtual_file_system> {
    file: &'operation mut SynchronousFile<'virtual_file_system>,
    operation: Operation,
    pending_yield: bool,
}
impl Drop for Guard<'_, '_> {
    fn drop(&mut self) {
        self.file.cancel_operation(self.operation);
    }
}

pub(crate) fn read<'file, 'buffer, 'virtual_file_system>(
    file: &'file mut SynchronousFile<'virtual_file_system>,
    buffer: &'buffer mut [u8],
    offset: Option<Size>,
) -> impl Future<Output = Result<usize>> + use<'file, 'buffer, 'virtual_file_system> {
    let pending_yield = file.charge_storage_units(transfer_units(buffer.len()));
    let mut guard = Guard {
        file,
        operation: Operation::Read,
        pending_yield,
    };
    poll_fn(move |context| {
        if guard.file.consume_yield(&mut guard.pending_yield, context) {
            return Poll::Pending;
        }
        guard.file.poll_read(context, buffer, offset)
    })
}

pub(crate) fn read_until<'file, 'buffer, 'delimiter, 'virtual_file_system>(
    file: &'file mut SynchronousFile<'virtual_file_system>,
    buffer: &'buffer mut [u8],
    delimiter: &'delimiter [u8],
) -> impl Future<Output = Result<usize>> + use<'file, 'buffer, 'delimiter, 'virtual_file_system> {
    let pending_yield = file.charge_storage_units(transfer_units(buffer.len()));
    let mut guard = Guard {
        file,
        operation: Operation::Read,
        pending_yield,
    };
    poll_fn(move |context| {
        if guard.file.consume_yield(&mut guard.pending_yield, context) {
            return Poll::Pending;
        }
        guard.file.poll_read_until(context, buffer, delimiter)
    })
}

/// Write `buffer`. When `charge` is `false`, the write is not charged and
/// cannot yield (see [`crate::File::write_to_path`]).
///
/// With the feature `stepped_block_scan`, a charged write also yields between
/// the steps of a scan for free blocks.
pub(crate) fn write<'file, 'buffer, 'virtual_file_system>(
    file: &'file mut SynchronousFile<'virtual_file_system>,
    buffer: &'buffer [u8],
    offset: Option<Size>,
    charge: bool,
) -> impl Future<Output = Result<usize>> + use<'file, 'buffer, 'virtual_file_system> {
    let pending_yield = charge && file.charge_storage_units(transfer_units(buffer.len()));
    let mut guard = Guard {
        file,
        operation: Operation::Write,
        pending_yield,
    };
    poll_fn(move |context| {
        if guard.file.consume_yield(&mut guard.pending_yield, context) {
            return Poll::Pending;
        }
        #[cfg(feature = "stepped_block_scan")]
        if charge {
            core::task::ready!(guard.file.poll_prepare_write(context, buffer.len(), offset))?;
        }
        guard.file.poll_write(context, buffer, offset)
    })
}

pub(crate) fn flush<'file, 'virtual_file_system>(
    file: &'file mut SynchronousFile<'virtual_file_system>,
) -> impl Future<Output = Result<()>> + use<'file, 'virtual_file_system> {
    let pending_yield = file.charge_storage_units(1);
    let mut guard = Guard {
        file,
        operation: Operation::Flush,
        pending_yield,
    };
    poll_fn(move |context| {
        if guard.file.consume_yield(&mut guard.pending_yield, context) {
            return Poll::Pending;
        }
        guard.file.poll_flush(context)
    })
}

pub(crate) async fn control<C>(
    file: &mut SynchronousFile<'_>,
    _command: C,
    argument: &C::Input,
) -> Result<C::Output>
where
    C: ControlCommand,
    C::Output: Default,
{
    let mut output = C::Output::default();
    control_raw(
        file,
        C::IDENTIFIER,
        AnyByLayout::from(argument),
        AnyByLayout::from_mutable(&mut output),
    )
    .await?;
    Ok(output)
}

pub(crate) async fn control_raw(
    file: &mut SynchronousFile<'_>,
    command: ControlCommandIdentifier,
    input: &AnyByLayout,
    output: &mut AnyByLayout,
) -> Result<()> {
    let guard = Guard {
        file,
        operation: Operation::Control,
        pending_yield: false,
    };
    poll_fn(|context| guard.file.poll_control(context, command, input, output)).await
}
