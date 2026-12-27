//! Tests the stack limit of `xila-stackful` on an emulated Cortex-M33.
//!
//! A stack overflow ends the program with a hard fault. The hard fault handler checks
//! the fault and the memory, then resets the processor for the next case. The number of
//! the case stays in memory across the reset. `mise run ci:stack-limit` runs the program.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout, alloc};
use core::{
    arch::{asm, naked_asm},
    future::pending,
    hint::black_box,
    panic::PanicInfo,
    slice,
};
use cortex_m::{
    peripheral::{SCB, SYST},
    register::msplim,
};
use cortex_m_rt::{entry, exception};
use cortex_m_semihosting::{debug, hprintln};
use embassy_futures::{block_on, poll_once, yield_now};
use portable_atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use stackful::{Coroutine, Stack, exit as exit_coroutine, suspend_on, suspend_on_cancellable};

const STACK_SIZE: usize = 4096;
/// The size of the painted guard that `xila-stackful` puts below each stack.
const GUARD_SIZE: usize = 64;
/// The memory below each limit that the test paints and checks, with the guard.
const PAINTED_SIZE: usize = 4096;
/// The paint of the guard. The test uses it for the other memory too.
const PAINT: u8 = 0xa5;

/// Gives increasing addresses, thus the test knows the order of the stacks.
struct Heap(AtomicUsize);

#[global_allocator]
static HEAP: Heap = Heap(AtomicUsize::new(0));

// SAFETY: each block is above the previous one and below the main stack.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let start = self.0.load(Relaxed).next_multiple_of(layout.align());
        self.0.store(start + layout.size(), Relaxed);
        assert!(start + layout.size() <= main_limit());
        start as *mut u8
    }

    unsafe fn dealloc(&self, _: *mut u8, _: Layout) {}
}

unsafe extern "C" {
    static _stack_end: u8;
}

fn main_limit() -> usize {
    &raw const _stack_end as usize
}

fn reset_heap() {
    HEAP.0.store(cortex_m_rt::heap_start() as usize, Relaxed);
}

/// The limit of the stack that must overflow.
static LIMIT: AtomicUsize = AtomicUsize::new(0);

/// The memory immediately below `LIMIT`.
fn painted() -> &'static mut [u8] {
    let start = LIMIT.load(Relaxed) - PAINTED_SIZE;
    // SAFETY: the heap has this memory, and only one caller uses it at a time.
    unsafe { slice::from_raw_parts_mut(start as *mut u8, PAINTED_SIZE) }
}

fn expect_overflow_at(limit: usize) {
    LIMIT.store(limit, Relaxed);
    painted().fill(PAINT);
}

/// Creates the stack that must overflow.
fn stack() -> Stack {
    // SAFETY: the block stays free. Its size is not zero.
    let below = unsafe { alloc(Layout::from_size_align_unchecked(PAINTED_SIZE, 16)) };
    let stack = Stack::new(STACK_SIZE);
    expect_overflow_at(below as usize + PAINTED_SIZE + GUARD_SIZE);
    stack
}

fn coroutine(stack: Stack, entry: impl FnOnce() + 'static) -> Coroutine {
    // SAFETY: the test builds with `panic = "abort"`. An overflow is the subject.
    unsafe {
        Coroutine::new(stack, || {
            entry();
            0
        })
    }
}

fn suspend() {
    suspend_on(yield_now());
}

/// Uses the stack in small frames until it overflows.
#[inline(never)]
#[expect(unconditional_recursion, reason = "the stack must overflow")]
fn overflow() {
    black_box([0_u32; 8]);
    overflow();
    black_box(());
}

/// Uses more than the stack and its guard in one frame, also when it is the frame of
/// the caller.
#[inline(always)]
fn overflow_in_one_frame() {
    black_box([0_u8; STACK_SIZE + PAINTED_SIZE / 2]);
}

/// Each case must end with a stack overflow.
const CASES: [(&str, fn()); 9] = [
    ("coroutine", || {
        block_on(coroutine(stack(), overflow));
    }),
    ("coroutine, one large frame after a suspension", || {
        block_on(coroutine(stack(), || {
            suspend();
            overflow_in_one_frame();
        }));
    }),
    ("nested coroutine", || {
        let outer = Stack::new(STACK_SIZE);
        let inner = stack();
        block_on(coroutine(outer, || {
            block_on(coroutine(inner, overflow));
        }));
    }),
    ("nested coroutine, one large frame at its start", || {
        let outer = Stack::new(STACK_SIZE);
        let inner = stack();
        block_on(coroutine(outer, || {
            block_on(coroutine(inner, overflow_in_one_frame));
        }));
    }),
    ("nested coroutine below the outer one", || {
        let inner = stack();
        block_on(coroutine(Stack::new(STACK_SIZE), || {
            block_on(coroutine(inner, overflow));
        }));
    }),
    ("nested coroutine after a suspension", || {
        let outer = Stack::new(STACK_SIZE);
        let inner = stack();
        block_on(coroutine(outer, || {
            block_on(coroutine(inner, || {
                suspend();
                overflow();
            }));
        }));
    }),
    ("coroutine after its nested coroutine", || {
        block_on(coroutine(stack(), || {
            block_on(coroutine(Stack::new(STACK_SIZE), suspend));
            overflow();
        }));
    }),
    ("main stack", || {
        expect_overflow_at(main_limit());
        overflow();
    }),
    ("main stack after a coroutine", || {
        block_on(coroutine(Stack::new(STACK_SIZE), suspend));
        expect_overflow_at(main_limit());
        overflow();
    }),
];

/// The number of the case. The emulator starts with zeros in the memory.
#[unsafe(link_section = ".uninit.CASE")]
static CASE: AtomicUsize = AtomicUsize::new(0);

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[exception]
fn SysTick() {
    // Zero permits all addresses: no side of a switch has this limit here.
    assert_ne!(msplim::read(), 0);
    INTERRUPTED.store(true, Relaxed);
}

/// Runs `operation` again and again, each time with an interrupt one instruction later,
/// until the interrupt is later than the end. Returns the number of interrupts.
fn sweep(timer: &mut SYST, operation: fn()) -> usize {
    /// Instructions for each tick of the timer in the emulator.
    const TICK: usize = 50;
    for delay in 0.. {
        reset_heap();
        INTERRUPTED.store(false, Relaxed);
        timer.set_reload((delay / TICK + 1) as u32);
        timer.clear_current();
        timer.enable_interrupt();
        timer.enable_counter();
        // SAFETY: jumps into a block of `nop`, which ends after the block.
        unsafe {
            asm!(
                "adr {address}, 2f",
                "add {address}, {address}, {skip}, lsl #1",
                "orr {address}, {address}, #1",
                "bx {address}",
                ".balign 4",
                "2:",
                ".rept {TICK}",
                "nop",
                ".endr",
                address = out(reg) _,
                skip = in(reg) delay % TICK,
                TICK = const TICK,
            );
        }
        operation();
        timer.disable_counter();
        assert_eq!(msplim::read() as usize, main_limit());
        if !INTERRUPTED.load(Relaxed) {
            return delay;
        }
    }
    unreachable!()
}

/// Runs a coroutine when it is dropped.
struct Nested(Option<Stack>);

impl Drop for Nested {
    fn drop(&mut self) {
        block_on(coroutine(self.0.take().unwrap(), suspend));
    }
}

/// Suspends an outer and an inner coroutine, and ends both. The outer coroutine polls
/// the inner one itself: `suspend_on` would poll it on the main stack. The inner one
/// ends with `exit`, or with a cancellation that runs a third coroutine.
fn switch(outer: Stack, inner: Stack, cancelled: Stack, nested: Stack) {
    block_on(coroutine(outer, || {
        let limit = msplim::read();
        block_on(coroutine(inner, || {
            suspend();
            // SAFETY: the frames of this coroutine own nothing.
            unsafe { exit_coroutine(0) }
        }));
        assert_eq!(msplim::read(), limit);
        suspend();
        let mut cancelled = coroutine(cancelled, || {
            let nested = Nested(Some(nested));
            suspend_on_cancellable(async move {
                let _nested = nested;
                pending::<()>().await;
            });
        });
        assert!(poll_once(&mut cancelled).is_pending());
        drop(cancelled);
        assert_eq!(msplim::read(), limit);
    }));
}

#[entry]
fn main() -> ! {
    reset_heap();
    if let Some((name, run)) = CASES.get(CASE.load(Relaxed)) {
        hprintln!("overflow: {}", name);
        run();
        panic!("no stack overflow");
    }
    let mut timer = cortex_m::Peripherals::take().unwrap().SYST;
    let inner_above = sweep(&mut timer, || {
        let [outer, inner, cancelled, nested] = [(); 4].map(|()| Stack::new(STACK_SIZE));
        switch(outer, inner, cancelled, nested);
    });
    let inner_below = sweep(&mut timer, || {
        let [nested, cancelled, inner, outer] = [(); 4].map(|()| Stack::new(STACK_SIZE));
        switch(outer, inner, cancelled, nested);
    });
    hprintln!("sweep: {} interrupts", inner_above + inner_below);
    // Less means that the interrupts did not reach the switches.
    assert!(inner_above > 1000 && inner_below > 1000);
    exit(debug::EXIT_SUCCESS)
}

/// Uses the main stack from its top: `MSP` can be at the limit.
#[unsafe(naked)]
#[unsafe(no_mangle)]
extern "C" fn HardFault() -> ! {
    naked_asm!(
        "ldr r0, =_stack_start",
        "msr MSP, r0",
        "b {}",
        sym check_fault
    )
}

extern "C" fn check_fault() -> ! {
    const STACK_OVERFLOW: u32 = 1 << 20;
    // SAFETY: a read of the fault status has no effect.
    let status = unsafe { (*SCB::PTR).cfsr.read() };
    let case = CASE.load(Relaxed);
    assert!(case < CASES.len(), "fault in the sweep: {status:#x}");
    assert_eq!(status, STACK_OVERFLOW);
    assert_eq!(msplim::read() as usize, LIMIT.load(Relaxed));
    assert!(painted().iter().all(|byte| *byte == PAINT));
    CASE.store(case + 1, Relaxed);
    SCB::sys_reset()
}

#[panic_handler]
fn panic(information: &PanicInfo) -> ! {
    // SAFETY: the program ends here. The message must not cause a second overflow.
    unsafe { msplim::write(0) };
    hprintln!("{}", information);
    exit(debug::EXIT_FAILURE)
}

fn exit(status: debug::ExitStatus) -> ! {
    debug::exit(status);
    unreachable!()
}
