#![no_std]
#![no_main]

#[cfg(any(feature = "mqtt", feature = "multicast_dns"))]
extern crate alloc;

use core::arch::asm;
use core::future::Future;
use core::hint::{black_box, spin_loop};
use core::mem::MaybeUninit;
use core::pin::pin;
use core::task::{Context, Poll, Waker};
use xila::file_system::DirectBlockDevice;
use xila::{
    authentication, executable, little_fs, memory, network, task, time, users, virtual_file_system,
};

static HEAP: memory::RegionManager<1> = memory::RegionManager::new(
    [memory::RegionDescriptor::new(memory::CapabilityFlags::all())],
    None,
);
memory::instantiate_global_allocator!(&HEAP);

struct ProbeClock;

embassy_time_driver::time_driver_impl!(static CLOCK: ProbeClock = ProbeClock);

impl embassy_time_driver::Driver for ProbeClock {
    fn now(&self) -> u64 {
        black_box(0)
    }

    fn schedule_wake(&self, deadline: u64, waker: &Waker) {
        black_box((deadline, waker));
    }
}

struct InterruptMask;
critical_section::set_impl!(InterruptMask);

unsafe impl critical_section::Impl for InterruptMask {
    unsafe fn acquire() -> bool {
        let mask: u32;
        unsafe { asm!("mrs {}, PRIMASK", "cpsid i", out(reg) mask, options(nostack)) };
        mask == 0
    }

    unsafe fn release(was_enabled: bool) {
        if was_enabled {
            unsafe { asm!("cpsie i", options(nostack)) };
        }
    }
}

#[unsafe(no_mangle)]
fn __pender(context: *mut ()) {
    black_box(context);
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        spin_loop();
    }
}

fn drive<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}

/// A console that keeps each message opaque to the compiler.
struct Console;

impl xila::log::LoggerTrait for Console {
    fn enabled(&self, level: xila::log::Level) -> bool {
        level <= xila::log::LevelFilter::Information
    }

    fn write(&self, arguments: core::fmt::Arguments) {
        black_box(arguments);
    }
}

struct Inputs {
    #[cfg(feature = "native_loader")]
    program: (&'static [u8], &'static dyn native_loader::ExecutableMemory),
    #[cfg(feature = "native_executables")]
    native: &'static executable::NativeFormat,
    #[cfg(feature = "native_stored_executables")]
    stored: Option<&'static xila::code_store::Store<'static>>,
    #[cfg(feature = "native_stored_image")]
    installed: (
        &'static xila::code_store::Store<'static>,
        u32,
        xila::code_store::Digest,
    ),
    #[cfg(feature = "code_store")]
    storage: (
        &'static mut dyn xila::code_store::Backend,
        &'static [u8],
        &'static [u8],
    ),
    heap: &'static mut [MaybeUninit<u8>],
    block_device: &'static dyn DirectBlockDevice,
    time_manager: &'static time::Manager<'static>,
    users_manager: &'static users::Manager,
    task: task::TaskIdentifier,
    executable: &'static executable::ExecutableContext,
    standard: executable::Standard<'static>,
    path: &'static str,
    user_name: &'static str,
    password: &'static str,
    group: users::GroupIdentifier,
    group_name: &'static str,
    group_users: &'static [users::UserIdentifier],
    network: &'static network::Manager,
    address: network::IpAddress,
    port: network::Port,
    #[cfg(feature = "console_protocol")]
    console_input: &'static [u8],
    #[cfg(feature = "graphics")]
    screen: &'static dyn xila::file_system::DirectCharacterDevice,
    #[cfg(feature = "keyboard")]
    file_system: &'static virtual_file_system::VirtualFileSystem,
}

#[cfg(feature = "graphics")]
struct GraphicsCall<'a> {
    state: &'a mut xila::graphics::call::State,
    transport: &'a mut dyn xila::graphics::call::Transport,
    request: &'a xila::graphics::call::Call,
}

// The linker retains this entry point. Its inputs stand in for board devices
// and values supplied at run time, so LTO cannot specialize them as constants.
#[unsafe(no_mangle)]
fn probe(inputs: Inputs, #[cfg(feature = "graphics")] graphics_call: GraphicsCall<'_>) {
    #[cfg(feature = "code_store")]
    let _ = black_box(measure_store(inputs.storage));
    #[cfg(feature = "native_loader")]
    {
        let (bytes, memory) = inputs.program;
        if let Ok(image) = native_loader::LoadedImage::load(bytes, memory, black_box(65536)) {
            // SAFETY: the probe only links. A platform supplies a trusted image.
            let _ = unsafe { image.start(stackful::Stack::new(16384), black_box(<_>::default())) }
                .map(|process| black_box(drive(process)));
        }
    }
    #[cfg(feature = "native_stored_image")]
    {
        let (store, generation, digest) = inputs.installed;
        #[cfg(feature = "install_native_image")]
        let _ = black_box(measure_installation(store, inputs.program.0, digest));
        if let Ok(image) = native_loader::StoredImage::open(store, generation, digest) {
            // SAFETY: as for the loaded image.
            let _ = unsafe { image.start(stackful::Stack::new(16384), black_box(<_>::default())) }
                .map(|process| black_box(drive(process)));
        }
    }
    // A board registers these formats. `execute` reads them from the context.
    #[cfg(feature = "native_executables")]
    let _ = black_box(inputs.native.registration());
    #[cfg(feature = "native_stored_executables")]
    {
        // SAFETY: the probe only links.
        let format = unsafe { executable::StoredNativeFormat::new(inputs.stored, 16384) };
        let format: &dyn executable::FormatHandler = &format;
        let _ = black_box(format);
    }
    static TASK_MANAGER: task::Manager = task::Manager::new();
    let task_manager = &TASK_MANAGER;
    #[cfg(feature = "terminal_interrupt")]
    {
        let context = Context::from_waker(black_box(Waker::noop()));
        if let Ok(task) = task_manager.foreground_task(&context, black_box(1)) {
            let _ = black_box(task.interrupt());
        }
        let _ = black_box(drive(task_manager.follow_parent_interrupts()));
        let _ = black_box(task_manager.take_interrupt(inputs.task));
    }
    assert!(HEAP.init_region_from_slice(0, inputs.heap));
    #[cfg(feature = "heap_statistics")]
    let _ = black_box(memory::global_manager().get_heap_region_statistics(black_box(0)));
    // Without a logger, the linker removes each log call and its message.
    let _ = xila::log::initialize(&Console);
    #[cfg(feature = "log_ring")]
    {
        static RING: xila::log::ring::RingBuffer<2048> = xila::log::ring::RingBuffer::new();
        xila::log::ring::install(&RING, || core::time::Duration::from_secs(black_box(0)));
        // The crash report reads the tail.
        let mut tail = [0; 64];
        black_box(xila::log::snapshot_tail(black_box(&mut tail)));
        black_box(tail);
    }
    let _ = black_box(drive(task_manager.spawn(
        inputs.task,
        "size probe",
        None,
        |task| async move { black_box(task) },
    )));

    let _ = black_box(inputs.users_manager.add_group(
        inputs.group,
        inputs.group_name,
        inputs.group_users,
    ));

    if let Ok(storage) =
        little_fs::FileSystem::new(inputs.block_device, little_fs::Options::new(256))
    {
        let file_system = virtual_file_system::initialize(
            task_manager,
            inputs.users_manager,
            inputs.time_manager,
            storage,
            1,
        )
        .unwrap();
        #[cfg(feature = "log_ring")]
        let _ = black_box(drive(drivers_core::log::mount(&file_system, inputs.task)));
        #[cfg(feature = "volume_statistics")]
        let _ = black_box(drive(
            file_system.get_volume_statistics(inputs.task, black_box(&"/")),
        ));
        let context = authentication::Context {
            virtual_file_system: &file_system,
            task_manager,
            users_manager: inputs.users_manager,
            task: inputs.task,
        };
        let _ = black_box(drive(authentication::user::authenticate_user(
            &context,
            inputs.user_name,
            inputs.password,
        )));

        #[cfg(feature = "tcp_client_device")]
        {
            // The mounted node keeps every operation of the device linked.
            let device = network::tcp_client::TcpClientDevice::new(inputs.network, task_manager);
            let _ = black_box(drive(device.mount(&file_system, inputs.task)));
        }

        #[cfg(feature = "mqtt")]
        {
            // The mounted node keeps the device and its session task linked.
            let device = network::mqtt::MqttClientDevice::new(
                inputs.network,
                task_manager,
                network::mqtt::Configuration::DEFAULT,
            );
            let _ = black_box(drive(file_system.mount_static(
                inputs.task,
                "/devices/mqtt",
                virtual_file_system::ItemStatic::CharacterDevice(alloc::boxed::Box::leak(
                    alloc::boxed::Box::new(device),
                )),
            )));
        }

        #[cfg(feature = "multicast_dns")]
        {
            let file_system: &'static virtual_file_system::VirtualFileSystem =
                alloc::boxed::Box::leak(alloc::boxed::Box::new(file_system));
            let service = network::multicast_dns::Service::new(
                task_manager,
                inputs.network,
                inputs.time_manager,
                file_system,
            );
            #[cfg(feature = "multicast_dns_services")]
            let service = service
                .with_announcements(&[network::multicast_dns::Announcement {
                    service_type: "_http._tcp",
                    port: 80,
                    text: &["path=/"],
                }])
                .unwrap();
            let _ = black_box(drive(service.start(inputs.task)));
        }
    }

    #[cfg(feature = "services")]
    let _ = black_box(drive(xila::services::start(inputs.executable, inputs.task)));

    let _ = black_box(drive(executable::execute(
        inputs.executable,
        inputs.path,
        Default::default(),
        inputs.standard,
        None,
    )));

    let (device, controller) = network::create_loopback_device();
    let _ = black_box(drive(inputs.network.mount_interface(
        inputs.task,
        "loopback",
        device,
        controller,
        None,
    )));
    if let Ok(mut socket) = drive(inputs.network.new_tcp_socket(256, 256, None)) {
        let _ = black_box(drive(socket.connect(inputs.address, inputs.port)));
    }

    #[cfg(feature = "console_protocol")]
    probe_console(inputs.console_input);

    #[cfg(feature = "http_server")]
    probe_http(inputs.path.as_bytes());

    #[cfg(feature = "graphics")]
    {
        let manager = black_box(drive(xila::graphics::initialize_with_input_devices(
            inputs.time_manager,
            inputs.screen,
            &[],
            128,
            false,
        )));
        #[cfg(feature = "graphics_capture")]
        drive(probe_capture(&manager));
        #[cfg(feature = "keyboard")]
        {
            drive(manager.enable_on_screen_keyboard());
            // The login restores the layout with the appearance of the user.
            drive(xila::graphics::appearance::restore_appearance(
                &manager,
                inputs.file_system,
                inputs.task,
            ));
            let _ = black_box(drive(
                manager.r#loop(|duration| async move { _ = black_box(duration) }),
            ));
        }
        drop(manager);
        let _ = black_box(xila::graphics::call::execute(
            graphics_call.state,
            graphics_call.transport,
            graphics_call.request,
        ));
    }
}

#[cfg(feature = "graphics_capture")]
async fn probe_capture(manager: &xila::graphics::Manager) {
    use xila::graphics::screenshot::{DEFAULT_SCREEN_CAPTURE_BAND_ROWS, ScreenCaptureFormat};

    if let Ok(mut capture) = manager
        .begin_screen_capture(
            ScreenCaptureFormat::Rgb565,
            DEFAULT_SCREEN_CAPTURE_BAND_ROWS,
        )
        .await
    {
        black_box(capture.metadata());
        while let Ok(Some(band)) = capture.next_band().await {
            black_box(band);
        }
    }
}

#[cfg(feature = "console_protocol")]
fn probe_console(input: &[u8]) {
    use console_protocol::{Event, LineDecoder, MAXIMUM_LINE, encode_frame};

    let mut decoder = LineDecoder::new();
    let mut output = [0; MAXIMUM_LINE];
    for &byte in input {
        if let Some(Event::Line {
            frame: Some(Ok(frame)),
            ..
        }) = decoder.push(byte)
            && let Ok(message) = frame.message
            && let Ok(length) = encode_frame(frame.number, &message, &mut output)
        {
            black_box(&output[..length]);
        }
    }
}

#[cfg(feature = "code_store")]
#[inline(never)]
fn measure_store(
    (backend, chunk, expected): (&mut dyn xila::code_store::Backend, &[u8], &[u8]),
) -> xila::code_store::Result<()> {
    use xila::code_store::{Check, Digest, Layout, Store};
    let layout = black_box(Layout {
        identifier: 1,
        start: 4096,
        end: 131072,
    });
    let store = Store::open(backend, layout)?;
    let digest = Digest::decode(black_box(1), expected)?;
    let mut writer = store.reserve(black_box(4096))?;
    for _ in 0..16 {
        writer.write(chunk)?;
    }
    let generation = writer.verify(digest)?.activate()?;
    let lease = store.acquire(
        generation,
        digest,
        if black_box(false) {
            Check::Always
        } else {
            Check::FirstUse
        },
    )?;
    black_box(&lease);
    black_box(store.next_active(black_box(0))?);
    store.retire(generation, digest)
}

#[cfg(feature = "http_server")]
fn probe_http(input: &[u8]) {
    use xila_http::server::{CONTINUE, EMPTY_HEADER, Header, parse_request_head};
    let mut headers = [EMPTY_HEADER; 16];
    match parse_request_head(input, 2048, &mut headers) {
        Ok(Some(request)) => {
            if request.expect_continue {
                black_box(CONTINUE);
            }
            let mut output = [0; 256];
            let fields = [Header {
                name: black_box("Content-Type"),
                value: black_box(b"text/plain"),
            }];
            let _ = black_box(request.response_writer().write(
                &mut output,
                black_box(200),
                &fields,
                black_box(input),
            ));
            black_box(request);
        }
        Ok(None) => {}
        Err(error) => {
            black_box(error.response());
        }
    }
}

#[cfg(feature = "install_native_image")]
fn measure_installation(
    store: &xila::code_store::Store<'_>,
    file: &[u8],
    digest: xila::code_store::Digest,
) -> Option<u32> {
    let count = native_loader::prefix_size(file).ok()?;
    let (prefix, image) = file.split_at_checked(count)?;
    let mut storage = [0; 1024];
    let input = storage.get_mut(..count)?;
    input.copy_from_slice(prefix);
    let mut installation =
        native_loader::Installation::begin(store, file.len() as u32, input).ok()?;
    let mut buffer = [0; 256];
    for chunk in image.chunks(buffer.len()) {
        buffer[..chunk.len()].copy_from_slice(chunk);
        installation.write(&mut buffer[..chunk.len()]).ok()?;
    }
    let (verified, stored) = installation.verify(digest).ok()?;
    black_box((verified.generation(), stored.fields()));
    verified.activate().ok()
}
