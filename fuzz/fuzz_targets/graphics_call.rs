#![no_main]

use core::task::{Context, Poll};
use std::sync::OnceLock;

use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{
    Manager,
    call::{Call, Error, Function, LinearMemory, MAX_ARGUMENTS, State, Word, execute},
};
use libfuzzer_sys::fuzz_target;
use shared::AnyByLayout;

testing_support::instantiate_global_allocator!();

/// Size of the guest linear memory of one input.
const MEMORY_SIZE: usize = 4096;
/// Offset of the 32-bit result word in the guest memory.
const RESULT: Word = 8;
/// Calls per input.
const MAXIMUM_CALLS: usize = 24;
/// Calls whose result can be the parent of a new widget.
const CONTAINERS: [Function; 4] = [
    Function::WindowCreate,
    Function::ObjectCreate,
    Function::ButtonCreate,
    Function::TabviewAddTab,
];

/// A 320 x 240 screen that accepts every frame.
struct Screen;
impl MountOperations for Screen {}
impl DirectCharacterDevice for Screen {}
impl DirectBaseOperations for Screen {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }
    fn write(&self, _: &mut Context<'_>, bytes: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Ok(bytes.len()))
    }
    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<io_error::Result<()>> {
        Poll::Ready(match command {
            GET_RESOLUTION::IDENTIFIER => GET_RESOLUTION::cast_output(output)
                .map(|resolution| *resolution = Point::new(320, 240)),
            WAS_RESIZED::IDENTIFIER => WAS_RESIZED::cast_output(output).map(|resized| *resized = 0),
            SET_DRAWING_AREA::IDENTIFIER => Ok(()),
            _ => Err(io_error::Kind::Unsupported),
        })
    }
}

/// The graphics manager and every declared call with its argument count.
struct Setup {
    manager: &'static Manager,
    calls: Vec<(Function, usize)>,
    /// `XILA_FUZZ_TRACE` is set: print each call, to reproduce a crash.
    trace: bool,
}

fn setup() -> &'static Setup {
    static SETUP: OnceLock<Setup> = OnceLock::new();
    SETUP.get_or_init(|| {
        let time = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let manager: &'static Manager = Box::leak(Box::new(task::block_on(
            graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false),
        )));
        graphics::set_ffi_manager(manager);
        // Find the argument count of each call: the first count that the
        // call table accepts.
        let mut bytes = vec![0; 64];
        let mut memory = LinearMemory::new(&mut bytes, 32);
        let mut state = State::new(Some(manager));
        let mut calls = Vec::new();
        for id in 0..=u16::MAX {
            let Some(function) = Function::from_id(i32::from(id)) else {
                continue;
            };
            if let Some(count) = (0..=MAX_ARGUMENTS).find(|&count| {
                let call = Call {
                    function: function.id(),
                    arguments: [0; MAX_ARGUMENTS],
                    count: count as i32,
                    result: 0,
                };
                execute(&mut state, &mut memory, &call) != Err(Error::InvalidArgumentsCount)
            }) {
                calls.push((function, count));
            }
        }
        drop(state);
        Setup {
            manager,
            calls,
            trace: std::env::var_os("XILA_FUZZ_TRACE").is_some(),
        }
    })
}

/// Reads the input bytes in order. Missing bytes read as zero.
struct Input<'a>(&'a [u8]);

impl Input<'_> {
    fn byte(&mut self) -> u8 {
        let (&byte, rest) = self.0.split_first().unwrap_or((&0, &[]));
        self.0 = rest;
        byte
    }
    fn word(&mut self) -> u32 {
        u32::from_le_bytes([self.byte(), self.byte(), self.byte(), self.byte()])
    }
}

// The graphics call executor behind the Wasm host: a guest names a call by
// its catalog ID and passes words that are scalars, object handles or offsets
// into its linear memory. The input fills the guest memory, then gives a
// sequence of calls. Each argument starts with a selector byte: a small
// number, a handle that an earlier call returned, an offset into the guest
// memory, or a raw 32-bit word. The parent of a new widget is always a
// window, a plain object, a button or a tab (xila-project/core#993). Set
// `XILA_FUZZ_TRACE` to print each call.
fuzz_target!(|data: &[u8]| {
    let setup = setup();
    let Some((memory_bytes, calls)) = data.split_at_checked(data.len().min(256)) else {
        return;
    };
    let mut bytes = vec![0; MEMORY_SIZE];
    bytes[64..64 + memory_bytes.len()].copy_from_slice(memory_bytes);
    let mut memory = LinearMemory::new(&mut bytes, 32);
    let mut state = State::new(Some(setup.manager));
    let mut handles: Vec<Word> = Vec::new();
    let mut containers: Vec<Word> = Vec::new();
    let mut input = Input(calls);

    for _ in 0..MAXIMUM_CALLS {
        if input.0.is_empty() {
            break;
        }
        let selector = usize::from(u16::from_le_bytes([input.byte(), input.byte()]));
        let (function, count) = setup.calls[selector % setup.calls.len()];
        let mut arguments = [0; MAX_ARGUMENTS];
        for argument in arguments.iter_mut().take(count) {
            let selector = input.byte();
            *argument = match selector & 3 {
                0 => Word::from(selector >> 2),
                1 => handles
                    .get(usize::from(selector >> 2) % handles.len().max(1))
                    .copied()
                    .unwrap_or(0),
                2 => 64 + Word::from(input.byte()),
                _ => input.word() as Word,
            };
        }
        // A new widget gets a container as its parent: widgets with internal
        // children crash LVGL as parents (xila-project/core#993).
        let name = format!("{function:?}");
        if name.ends_with("Create") && count > 0 {
            arguments[0] = containers
                .get(arguments[0] % containers.len().max(1))
                .copied()
                .unwrap_or(0);
        }
        let call = Call {
            function: function.id(),
            arguments,
            count: count as i32,
            result: RESULT,
        };
        bytes_clear_result(&mut memory);
        let outcome = execute(&mut state, &mut memory, &call);
        let result = read_result(&memory);
        if setup.trace {
            eprintln!(
                "{function:?}{:?} -> {outcome:?}, result {result:#x}",
                &arguments[..count]
            );
        }
        if outcome.is_ok() && result != 0 && handles.len() < 64 {
            handles.push(result);
            if CONTAINERS.contains(&function) {
                containers.push(result);
            }
        }
    }
    drop(state);
});

fn bytes_clear_result(memory: &mut LinearMemory<'_>) {
    use graphics::call::Transport;
    memory.bytes_mut(RESULT, 4).unwrap().fill(0);
}

fn read_result(memory: &LinearMemory<'_>) -> Word {
    use graphics::call::Transport;
    u32::from_le_bytes(memory.bytes(RESULT, 4).unwrap().try_into().unwrap()) as Word
}
