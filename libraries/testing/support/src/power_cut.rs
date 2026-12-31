//! A block device that loses its power at a chosen operation.

use core::task::{Context, Poll};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectBlockDevice,
    DirectSynchronousOperations, MemoryDevice, MountOperations, Size, block_device::ERASE,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;
use std::sync::Mutex;

/// A block device in memory. After a power cut, each program and each erase
/// operation fails and changes nothing, until [`Self::restore_power`].
pub struct PowerCutDevice {
    memory: MemoryDevice<512>,
    state: Mutex<State>,
}

struct State {
    /// Program and erase operations that the device received with power.
    operations: usize,
    /// Operations until the power cut. `None`: no cut.
    remaining: Option<usize>,
    /// The operation at the cut changes the first half of its bytes.
    torn: bool,
    has_power: bool,
}

impl PowerCutDevice {
    /// A device that holds `image`, with power.
    pub fn new(image: Vec<u8>) -> &'static Self {
        Box::leak(Box::new(Self {
            memory: MemoryDevice::from_vec(image),
            state: Mutex::new(State {
                operations: 0,
                remaining: None,
                torn: false,
                has_power: true,
            }),
        }))
    }

    /// The number of program and erase operations until now.
    pub fn operations(&self) -> usize {
        self.state.lock().unwrap().operations
    }

    /// Cut the power after `operations` more program and erase operations. With
    /// `torn`, the next operation then changes the first half of its bytes.
    pub fn cut_after(&self, operations: usize, torn: bool) {
        let mut state = self.state.lock().unwrap();
        state.remaining = Some(operations);
        state.torn = torn;
    }

    /// Give the power back. The return value tells if it was cut.
    pub fn restore_power(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        state.remaining = None;
        !core::mem::replace(&mut state.has_power, true)
    }

    /// The contents of the device.
    pub fn image(&self) -> Vec<u8> {
        let count = self.memory.get_block_count().unwrap() as usize;
        let mut image = vec![0; count * 512];
        self.memory.read_sync(&mut image, 0).unwrap();
        image
    }

    fn change(&self, context: &mut Context<'_>, bytes: &[u8], position: Size) -> Result<usize> {
        let mut state = self.state.lock().unwrap();
        if !state.has_power {
            return Err(Kind::InputOutput);
        }
        let mut stored = bytes;
        match state.remaining.as_mut() {
            Some(0) => {
                state.has_power = false;
                stored = &bytes[..if state.torn { bytes.len() / 2 } else { 0 }];
            }
            Some(remaining) => *remaining -= 1,
            None => {}
        }
        if let Poll::Ready(result) = self.memory.write(context, stored, position) {
            result?;
        }
        if !state.has_power {
            return Err(Kind::InputOutput);
        }
        state.operations += 1;
        Ok(bytes.len())
    }
}

impl DirectBaseOperations for PowerCutDevice {
    fn read(
        &self,
        context: &mut Context<'_>,
        buffer: &mut [u8],
        position: Size,
    ) -> Poll<Result<usize>> {
        self.memory.read(context, buffer, position)
    }

    fn write(
        &self,
        context: &mut Context<'_>,
        buffer: &[u8],
        position: Size,
    ) -> Poll<Result<usize>> {
        Poll::Ready(self.change(context, buffer, position))
    }

    fn control(
        &self,
        context: &mut Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        if command != ERASE::IDENTIFIER {
            return self.memory.control(context, command, input, output);
        }
        file_system::ready(|| {
            let range = ERASE::cast_input(input)?;
            let erased = vec![0xFF; range.size as usize];
            self.change(context, &erased, range.position).map(drop)
        })
    }
}

impl MountOperations for PowerCutDevice {}
impl DirectBlockDevice for PowerCutDevice {}

/// Call `operation` on a copy of `image`, with a power cut at each program and
/// erase operation, complete and torn. After each cut, call `check` on the
/// device with power, then once more for the operation without a cut. The
/// second argument of `check` tells if the power was cut.
///
/// The return value is the number of program and erase operations.
pub async fn check_each_power_cut(
    image: &[u8],
    operation: impl AsyncFn(&'static PowerCutDevice),
    check: impl AsyncFn(&'static PowerCutDevice, bool),
) -> usize {
    for operations in 0.. {
        for torn in [false, true] {
            let device = PowerCutDevice::new(image.to_vec());
            device.cut_after(operations, torn);
            operation(device).await;
            let was_cut = device.restore_power();
            check(device, was_cut).await;
            if !was_cut {
                return operations;
            }
        }
    }
    unreachable!()
}
