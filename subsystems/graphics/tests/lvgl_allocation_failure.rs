//! A failed LVGL allocation does not hang the graphics task (xila-project/core#1136).
//!
//! With the system allocator, the memory manager of this test refuses every
//! allocation above a limit. With LVGL's fixed pool (`mise run
//! test:graphics-pool`), the tests use up the pool.
//!
//! * A call through the executor stops with `ResourceLimit` before LVGL runs
//!   out of memory, and the calls that read or release still work.
//! * When LVGL fails anyway, its assertion ends the process with a report.
//!   With LVGL's default handler the process loops for ever. Each of these
//!   scenarios runs in its own process, because the assertion cannot return.
#![cfg(target_os = "linux")]

use core::{
    ptr::NonNull,
    sync::atomic::Ordering,
    task::{Context, Poll},
};
use device::screen::{GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::{
    Manager,
    call::{Call, Error, Function, LinearMemory, State, Transport, Word, execute},
    lvgl,
};
use memory::{CapabilityFlags, Layout, ManagerTrait};
use portable_atomic::AtomicUsize;
use shared::AnyByLayout;
use std::{
    alloc::{GlobalAlloc, System},
    sync::OnceLock,
    time::Duration,
};

/// A memory manager that fails every allocation that would take the used
/// memory above `LIMIT`.
struct LimitedManager {
    used: AtomicUsize,
}

static LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);
static REFUSED: AtomicUsize = AtomicUsize::new(0);

impl ManagerTrait for LimitedManager {
    unsafe fn allocate(&self, _: CapabilityFlags, layout: Layout) -> Option<NonNull<u8>> {
        let used = self.used.fetch_add(layout.size(), Ordering::Relaxed);
        if used.saturating_add(layout.size()) > LIMIT.load(Ordering::Relaxed) {
            self.used.fetch_sub(layout.size(), Ordering::Relaxed);
            REFUSED.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        let pointer = NonNull::new(unsafe { System.alloc(layout) });
        if pointer.is_none() {
            self.used.fetch_sub(layout.size(), Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn deallocate(&self, pointer: NonNull<u8>, layout: Layout) {
        unsafe { System.dealloc(pointer.as_ptr(), layout) };
        self.used.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    fn get_used(&self) -> usize {
        self.used.load(Ordering::Relaxed)
    }

    fn get_free(&self) -> usize {
        LIMIT
            .load(Ordering::Relaxed)
            .min(isize::MAX as usize)
            .saturating_sub(self.get_used())
    }
}

static MANAGER: LimitedManager = LimitedManager {
    used: AtomicUsize::new(0),
};
memory::instantiate_global_allocator!(&MANAGER);

/// Let the next allocations use `bytes` more than the memory used now.
fn allow_growth(bytes: usize) {
    LIMIT.store(MANAGER.get_used() + bytes, Ordering::Relaxed);
}

fn remove_limit() {
    LIMIT.store(usize::MAX, Ordering::Relaxed);
}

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

fn manager() -> &'static Manager {
    static MANAGER: OnceLock<&'static Manager> = OnceLock::new();
    MANAGER.get_or_init(|| {
        let time = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let manager: &'static Manager = Box::leak(Box::new(task::block_on(
            graphics::initialize_with_input_devices(time, &Screen, &[], 1024, false),
        )));
        graphics::set_ffi_manager(manager);
        manager
    })
}

/// The blocks that [`limit_growth`] took from a pool. Dropping them gives the
/// memory back.
struct Reservation(Vec<usize>);

impl Drop for Reservation {
    fn drop(&mut self) {
        manager()
            .with_lvgl_sync(|_| {
                for block in self.0.drain(..) {
                    unsafe { lvgl::lv_free(block as *mut core::ffi::c_void) };
                }
                Ok(())
            })
            .unwrap();
        remove_limit();
    }
}

impl Reservation {
    /// Leave LVGL about `bytes` of memory to allocate. With the system
    /// allocator the memory manager refuses more. A pool has the size that it
    /// was built with, so the test takes the rest of it until it drops the
    /// reservation.
    fn keep_free(&mut self, bytes: usize) {
        if cfg!(lvgl_system_heap) {
            allow_growth(bytes);
            return;
        }
        manager()
            .with_lvgl_sync(|_| {
                for step in [64 * 1024, 4 * 1024, 64] {
                    while monitor().free_size > bytes + step {
                        let block = unsafe { lvgl::lv_malloc(step) };
                        assert!(!block.is_null());
                        self.0.push(block as usize);
                    }
                }
                Ok(())
            })
            .unwrap();
    }
}

fn limit_growth(bytes: usize) -> Reservation {
    let mut reservation = Reservation(Vec::new());
    reservation.keep_free(bytes);
    reservation
}

/// Take all the memory that LVGL can allocate. The test keeps it.
fn use_up_memory() {
    if cfg!(lvgl_system_heap) {
        allow_growth(0);
        return;
    }
    let mut size = 1 << 22;
    while size >= 8 {
        if unsafe { lvgl::lv_malloc(size) }.is_null() {
            size /= 2;
        }
    }
}

fn monitor() -> lvgl::lv_mem_monitor_t {
    let mut monitor = lvgl::lv_mem_monitor_t::default();
    unsafe { lvgl::lv_mem_monitor(&mut monitor) };
    monitor
}

/// The free memory that LVGL reports.
fn free_memory() -> usize {
    manager()
        .with_lvgl_sync(|_| Ok(monitor().free_size))
        .unwrap()
}

/// The limit is global: tests that set it run one at a time.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

const RESULT: Word = 8;
const TEXT: Word = 64;

/// One guest: a linear memory, a process state and a window.
struct Guest {
    bytes: Vec<u8>,
    state: State,
    window: Word,
}

impl Guest {
    fn new() -> Self {
        let mut bytes = vec![0; 512];
        bytes[TEXT..TEXT + 6].copy_from_slice(b"hello\0");
        let mut guest = Self {
            bytes,
            state: State::new(Some(manager())),
            window: 0,
        };
        guest.window = guest.call(Function::WindowCreate, &[]).unwrap();
        guest
    }

    fn call(&mut self, function: Function, arguments: &[Word]) -> Result<Word, Error> {
        let mut words = [0; 7];
        words[..arguments.len()].copy_from_slice(arguments);
        let mut memory = LinearMemory::new(&mut self.bytes, 32);
        execute(
            &mut self.state,
            &mut memory,
            &Call {
                function: function.id(),
                arguments: words,
                count: arguments.len() as u32,
                result: RESULT,
            },
        )?;
        let bytes = memory.bytes(RESULT, 4).unwrap();
        Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as Word)
    }
}

use std::{
    io::Read,
    process::{Command, Stdio},
    time::Instant,
};

/// What a scenario did in its own process.
#[derive(Debug)]
enum Outcome {
    /// The scenario ended without a failure.
    Finished,
    /// The process stopped by itself, with this output.
    Stopped(String),
    /// The process was still running at the time limit: LVGL looped.
    Hung,
}

const SCENARIO_VARIABLE: &str = "XILA_ALLOCATION_SCENARIO";

/// Run a scenario in a new process. A failed LVGL assertion cannot return, so
/// a scenario that reaches one ends its process.
fn run_scenario(name: &str) -> Outcome {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "scenario", "--nocapture", "--test-threads=1"])
        .env(SCENARIO_VARIABLE, name)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            let mut output = String::new();
            child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut output)
                .unwrap();
            return if status.success() {
                Outcome::Finished
            } else {
                Outcome::Stopped(output)
            };
        }
        if start.elapsed() > Duration::from_secs(20) {
            child.kill().unwrap();
            let _ = child.wait();
            return Outcome::Hung;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The scenario that the parent process selected, run as its own process.
#[test]
fn scenario() {
    let Ok(name) = std::env::var(SCENARIO_VARIABLE) else {
        return;
    };
    let manager = manager();
    if name == "render_after_refusal" {
        render_after_refusal();
        return;
    }
    #[cfg(feature = "input_injection")]
    if name == "input_queue_reservation" {
        input_queue_reservation(manager);
        return;
    }
    // The limit also applies to the host panic reporter. Restore the allocator
    // and print the panic without a backtrace so the process can abort.
    std::panic::set_hook(Box::new(|information| {
        remove_limit();
        eprintln!("{information}");
    }));
    manager
        .with_lvgl_sync(|_| {
            let parent = unsafe { lvgl::lv_screen_active() };
            match name.as_str() {
                "object_creation" => {
                    use_up_memory();
                    unsafe { lvgl::lv_obj_create(parent) };
                }
                "style_change" => {
                    let object = unsafe { lvgl::lv_obj_create(parent) };
                    let style = Box::leak(Box::new(lvgl::lv_style_t::default()));
                    unsafe { lvgl::lv_style_init(style) };
                    use_up_memory();
                    unsafe { lvgl::lv_obj_add_style(object, style, 0) };
                }
                "drawing" => {
                    let label = unsafe { lvgl::lv_label_create(parent) };
                    unsafe { lvgl::lv_label_set_text(label, c"hello".as_ptr()) };
                    use_up_memory();
                    unsafe { lvgl::lv_refr_now(core::ptr::null_mut()) };
                }
                _ => panic!("unknown scenario"),
            }
            remove_limit();
            Ok(())
        })
        .unwrap();
}

#[cfg(feature = "input_injection")]
fn input_queue_reservation(manager: &Manager) {
    let point = Point::new(12, 17);
    let refused = REFUSED.load(Ordering::Relaxed);
    allow_growth(0);
    let result = task::block_on(manager.inject_pointer_move(point));
    remove_limit();
    assert_eq!(result, Err(graphics::Error::OutOfMemory));
    assert_eq!(REFUSED.load(Ordering::Relaxed), refused + 1);

    task::block_on(manager.inject_pointer_button(graphics::input::State::Pressed)).unwrap();
    manager
        .with_lvgl_sync(|_| {
            // SAFETY: the session protects the live input list. The manager owns the pointer.
            unsafe {
                let mut pointer = lvgl::lv_indev_get_next(core::ptr::null_mut());
                while !pointer.is_null()
                    && lvgl::lv_indev_get_type(pointer)
                        != lvgl::lv_indev_type_t_LV_INDEV_TYPE_POINTER
                {
                    pointer = lvgl::lv_indev_get_next(pointer);
                }
                assert!(!pointer.is_null());
                lvgl::lv_indev_read(pointer);
                let mut delivered = lvgl::lv_point_t::default();
                lvgl::lv_indev_get_point(pointer, &mut delivered);
                assert_eq!((delivered.x, delivered.y), (0, 0));
            }
            Ok(())
        })
        .unwrap();
    task::block_on(manager.inject_pointer_move(point)).unwrap();
}

/// Use up the memory down to the reserve through the executor, then render.
/// The reserve must be enough: a failed assertion ends the process.
fn render_after_refusal() {
    let mut guest = Guest::new();
    let _reservation = limit_growth(256 * 1024);
    let (created, error) = create_until_refused(&mut guest);
    assert_eq!(error, Error::ResourceLimit);
    assert!(!created.is_empty());
    manager()
        .with_lvgl_sync(|_| {
            unsafe {
                lvgl::lv_obj_invalidate(lvgl::lv_screen_active());
                lvgl::lv_refr_now(core::ptr::null_mut());
            }
            Ok(())
        })
        .unwrap();
}

fn assert_reported(name: &str) {
    match run_scenario(name) {
        Outcome::Stopped(output) => assert!(
            output.contains("LVGL assertion failed: out of memory"),
            "{name}: the process stopped without the report: {output}"
        ),
        other => panic!("{name}: LVGL did not report the failed allocation: {other:?}"),
    }
}

#[test]
fn a_failed_allocation_in_object_creation_is_reported() {
    assert_reported("object_creation");
}

// A pool can grow a block in place, so this failure is not certain with it.
#[cfg(lvgl_system_heap)]
#[test]
fn a_failed_allocation_in_a_style_change_is_reported() {
    assert_reported("style_change");
}

#[test]
fn a_failed_allocation_in_drawing_is_reported() {
    assert_reported("drawing");
}

#[test]
fn rendering_works_at_the_reserve_after_a_refusal() {
    match run_scenario("render_after_refusal") {
        Outcome::Finished => {}
        other => panic!("rendering failed at the reserve: {other:?}"),
    }
}

#[cfg(feature = "input_injection")]
#[test]
fn input_queue_reservation_failure_can_be_retried() {
    match run_scenario("input_queue_reservation") {
        Outcome::Finished => {}
        other => panic!("input queue reservation test failed: {other:?}"),
    }
}

/// Create labels until a call is refused. Return the objects created and the
/// refusal.
fn create_until_refused(guest: &mut Guest) -> (Vec<Word>, Error) {
    let mut created = Vec::new();
    loop {
        match guest.call(Function::LabelCreate, &[guest.window]) {
            Ok(label) => created.push(label),
            Err(error) => return (created, error),
        }
        assert!(created.len() < 100_000, "the limit was never reached");
    }
}

#[test]
fn guest_calls_stop_before_memory_runs_out() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut guest = Guest::new();
    let _reservation = limit_growth(256 * 1024);
    let (created, error) = create_until_refused(&mut guest);
    // The refused call left memory for rendering and no object behind it.
    let refused_at = free_memory();
    assert_eq!(error, Error::ResourceLimit);
    assert!(!created.is_empty());
    assert_eq!(
        guest.call(Function::LabelCreate, &[guest.window]),
        Err(Error::ResourceLimit)
    );
    // With a pool, LVGL can refuse first: it cannot place a block in the
    // free memory that is left in pieces. The system allocator ends at the
    // reserve, and a refused call does not allocate.
    if cfg!(lvgl_system_heap) {
        assert!(refused_at < 16 * 1024, "{refused_at} bytes are free");
        assert!(
            refused_at >= 8 * 1024,
            "the reserve is almost used up: {refused_at} bytes"
        );
        assert_eq!(
            free_memory(),
            refused_at,
            "a refused call must not allocate"
        );
    }

    // Calls that read or release still work, so the caller can recover.
    guest.call(Function::ObjectGetWidth, &[created[0]]).unwrap();
    for label in &created[..created.len() / 2] {
        guest.call(Function::ObjectDelete, &[*label]).unwrap();
    }
    guest.call(Function::LabelCreate, &[guest.window]).unwrap();
    // LVGL is intact: the rest of the objects can go through the call table.
    for label in &created[created.len() / 2..] {
        guest.call(Function::ObjectDelete, &[*label]).unwrap();
    }
}

#[test]
fn every_allocating_call_stops_at_the_reserve() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut guest = Guest::new();
    let window = guest.window;
    let label = guest.call(Function::LabelCreate, &[window]).unwrap();
    let mut reservation = limit_growth(256 * 1024);
    // Use up the memory down to the reserve.
    let (created, error) = create_until_refused(&mut guest);
    assert_eq!(error, Error::ResourceLimit, "{} created", created.len());
    assert!(!created.is_empty());
    reservation.keep_free(8 * 1024);
    let text = TEXT;
    let refused = [
        (Function::ButtonCreate, vec![window]),
        (Function::LabelSetText, vec![label, text]),
        (Function::TextareaCreate, vec![window]),
        (Function::ObjectSetBackground, vec![label, 0xff0000, 255, 0]),
        (Function::ObjectSetPadding, vec![label, 4]),
        (Function::ObjectAddFlag, vec![label, 1]),
        // These two allocate in LVGL (special attributes, style transitions
        // and animations), so they need the reserve like the calls above.
        (Function::ObjectRemoveFlag, vec![label, 1]),
        (Function::ObjectRemoveState, vec![label, 1]),
        (Function::WindowCreate, vec![]),
    ];
    for (function, arguments) in refused {
        assert_eq!(
            guest.call(function, &arguments),
            Err(Error::ResourceLimit),
            "{function:?}"
        );
    }
    drop(reservation);
    guest.call(Function::LabelSetText, &[label, text]).unwrap();
}

/// The calls that run without the reserve must stay within it: they run when
/// only the reserve is left, and they must not use it up.
#[test]
fn the_calls_without_a_reserve_stay_within_it() {
    let _serial = SERIAL.lock().unwrap_or_else(|error| error.into_inner());
    let mut guest = Guest::new();
    let window = guest.window;
    let mut reservation = limit_growth(256 * 1024);
    let (created, error) = create_until_refused(&mut guest);
    assert_eq!(error, Error::ResourceLimit);
    assert!(created.len() > 2);
    reservation.keep_free(8 * 1024);
    let at_reserve = free_memory();
    // Delete a label whose state changes first, as a focus change would.
    let mut lowest = at_reserve;
    for label in &created[..created.len() / 2] {
        guest.call(Function::ObjectGetWidth, &[*label]).unwrap();
        guest.call(Function::ObjectGetState, &[*label]).unwrap();
        guest.call(Function::ObjectDelete, &[*label]).unwrap();
        lowest = lowest.min(free_memory());
    }
    guest.call(Function::ObjectGetWidth, &[window]).unwrap();
    // The calls use a small part of the reserve at most, and release more.
    assert!(
        lowest + 4 * 1024 >= at_reserve,
        "free memory fell from {at_reserve} to {lowest} bytes"
    );
    assert!(free_memory() > at_reserve);
}
