//! A block device that fails every write after a limit, like a power cut.

use core::task::{Context as PollContext, Poll};
use file_system::{DirectBaseOperations, DirectBlockDevice, MemoryDevice, MountOperations, Size};
use std::sync::Mutex;

pub(crate) struct CutDevice {
    pub(crate) memory: MemoryDevice<512>,
    pub(crate) state: Mutex<CutState>,
}

pub(crate) struct CutState {
    pub(crate) writes: usize,
    limit: usize,
}

impl CutDevice {
    pub(crate) const CAPACITY: usize = 64 * 1024;

    pub(crate) fn new() -> &'static Self {
        Box::leak(Box::new(Self {
            memory: MemoryDevice::new(Self::CAPACITY),
            state: Mutex::new(CutState {
                writes: 0,
                limit: usize::MAX,
            }),
        }))
    }

    pub(crate) fn set_limit(&self, limit: usize) {
        *self.state.lock().unwrap() = CutState { writes: 0, limit };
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
        if state.writes >= state.limit {
            return Poll::Ready(Err(io_error::Kind::InputOutput));
        }
        state.writes += 1;
        self.memory.write(context, bytes, position)
    }

    /// Clear a block in two writes: a cut can leave one half. The default does one
    /// write for each byte, which gives 512 equivalent cuts for each block.
    fn write_pattern(
        &self,
        context: &mut PollContext<'_>,
        pattern: &[u8],
        count: usize,
        position: Size,
    ) -> Poll<io_error::Result<usize>> {
        let bytes = pattern.repeat(count);
        let mut total = 0;
        for half in bytes.chunks(256) {
            match self.write(context, half, position + total as Size) {
                Poll::Ready(Ok(length)) => total += length,
                result => return result,
            }
        }
        Poll::Ready(Ok(total))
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
