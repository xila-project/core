#![cfg(all(target_os = "linux", feature = "gpio-events", feature = "vfs"))]
#![allow(
    clippy::disallowed_types,
    reason = "Wake uses the standard Arc on Linux"
)]

mod support;

use std::{
    future::Future,
    pin::{Pin, pin},
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};

use device::gpio::{
    ABI_VERSION, CONFIGURE, ConfigureAbi, GET_CAPABILITIES, GET_LEVEL, RELEASE, VersionAbi,
};
use drivers_peripherals::{DeviceClass, gpio::GpioHandle};
use file_system::{AccessFlags, Flags, ReadyEvents, StateFlags, readiness::ReadinessWaiter};
use io_error::Kind;
use peripherals::gpio::{GpioMock, LineCapabilities, LineId, PinState};
use portable_atomic::{AtomicUsize, Ordering};
use support::initialize;
use virtual_file_system::{File, VirtualFileSystem};

const CAPABILITIES: LineCapabilities = LineCapabilities {
    input: true,
    output: true,
    pull_up: true,
    pull_down: true,
    open_drain: true,
};

const LINE: LineId = LineId::new(0);
const VERSION: VersionAbi = VersionAbi {
    version: ABI_VERSION,
    reserved: 0,
};
const INPUT: u8 = 0;
const OUTPUT: u8 = 1;
const NONE: u8 = 0;
const RISING: u8 = 1;
const FALLING: u8 = 2;
const BOTH: u8 = 3;

#[derive(Default)]
struct WakeCount(AtomicUsize);

impl Wake for WakeCount {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

impl WakeCount {
    fn new() -> (Arc<Self>, Waker) {
        let count = Arc::new(Self::default());
        (count.clone(), Waker::from(count))
    }

    fn count(&self) -> usize {
        self.0.load(Ordering::Acquire)
    }
}

fn poll_once<F: Future>(future: Pin<&mut F>, waker: &Waker) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(waker))
}

fn request(direction: u8, edge: u8) -> ConfigureAbi {
    ConfigureAbi {
        version: ABI_VERSION,
        direction,
        edge,
        ..Default::default()
    }
}

async fn configure(file: &mut File<'_>, direction: u8, edge: u8) -> io_error::Result<()> {
    file.control(CONFIGURE, &request(direction, edge))
        .await
        .map(drop)
}

/// Mounts one mock line and opens it with `state`.
async fn line(
    state: Option<StateFlags>,
) -> (
    &'static GpioMock<1>,
    &'static VirtualFileSystem,
    File<'static>,
) {
    let (task, virtual_file_system) = initialize().await;
    let controller = Box::leak(Box::new(GpioMock::new([CAPABILITIES])));
    GpioHandle::new(controller, LINE)
        .mount(virtual_file_system, task, "pin0")
        .await
        .unwrap();
    let flags = Flags::new(AccessFlags::READ_WRITE, None, state);
    let file = File::open(virtual_file_system, task, "/devices/gpio/pin0", flags)
        .await
        .unwrap();
    (controller, virtual_file_system, file)
}

#[task::test]
async fn an_edge_wakes_the_waiting_read_and_the_poller() {
    let (controller, virtual_file_system, mut file) = line(None).await;
    configure(&mut file, INPUT, BOTH).await.unwrap();
    let readiness = file.as_synchronous_file_mut().readiness();

    let (poller_count, poller) = WakeCount::new();
    let waiter = pin!(ReadinessWaiter::default());
    waiter.as_ref().register(&poller).unwrap();
    assert_eq!(
        readiness.events(ReadyEvents::READ),
        Ok((ReadyEvents::empty(), true))
    );

    let (reader_count, reader) = WakeCount::new();
    let mut level = [0xff];
    {
        let mut read = pin!(file.read(&mut level));
        assert!(poll_once(read.as_mut(), &reader).is_pending());

        controller.set_input_level(LINE, PinState::High).unwrap();
        assert_eq!(reader_count.count(), 1);
        assert_eq!(poller_count.count(), 1);
        assert_eq!(poll_once(read, &reader), Poll::Ready(Ok(1)));
    }
    assert_eq!(level, [1]);
    // The read took the event.
    assert_eq!(
        readiness.events(ReadyEvents::READ),
        Ok((ReadyEvents::empty(), true))
    );
    file.close(virtual_file_system).await.unwrap();
}

#[task::test]
async fn edges_before_a_read_give_one_event_with_the_newest_direction() {
    let (controller, virtual_file_system, mut file) = line(Some(StateFlags::NonBlocking)).await;
    configure(&mut file, INPUT, BOTH).await.unwrap();
    let readiness = file.as_synchronous_file_mut().readiness();
    let mut level = [0xff];
    assert_eq!(file.read(&mut level).await, Err(Kind::WouldBlock));

    controller.set_input_level(LINE, PinState::High).unwrap();
    assert_eq!(
        readiness.events(ReadyEvents::READ),
        Ok((ReadyEvents::READ, true))
    );
    controller.set_input_level(LINE, PinState::Low).unwrap();
    assert_eq!(file.read(&mut level).await, Ok(1));
    assert_eq!(level, [0]);
    assert_eq!(file.read(&mut level).await, Err(Kind::WouldBlock));
    file.close(virtual_file_system).await.unwrap();
}

#[task::test]
async fn only_the_selected_edge_is_an_event() {
    let (controller, virtual_file_system, mut file) = line(Some(StateFlags::NonBlocking)).await;
    let mut level = [0xff];

    for (edge, first, second) in [
        (RISING, PinState::High, PinState::Low),
        (FALLING, PinState::Low, PinState::High),
    ] {
        controller.set_input_level(LINE, second).unwrap();
        configure(&mut file, INPUT, edge).await.unwrap();
        controller.set_input_level(LINE, first).unwrap();
        assert_eq!(file.read(&mut level).await, Ok(1));
        assert_eq!(level, [u8::from(first.is_high())]);
        controller.set_input_level(LINE, second).unwrap();
        assert_eq!(file.read(&mut level).await, Err(Kind::WouldBlock));
        file.control(RELEASE, &VERSION).await.unwrap();
    }
    file.close(virtual_file_system).await.unwrap();
}

#[task::test]
async fn level_and_capabilities_do_not_wait() {
    let (controller, virtual_file_system, mut file) = line(None).await;
    assert_eq!(
        file.control(GET_CAPABILITIES, &VERSION).await.unwrap().edge,
        1
    );
    assert_eq!(
        file.control(GET_LEVEL, &VERSION).await,
        Err(Kind::DeviceUnavailable)
    );

    controller.set_input_level(LINE, PinState::High).unwrap();
    configure(&mut file, INPUT, FALLING).await.unwrap();
    assert_eq!(file.control(GET_LEVEL, &VERSION).await.unwrap().level, 1);

    // Without edge detection, `read` returns the level at once.
    configure(&mut file, INPUT, NONE).await.unwrap();
    let readiness = file.as_synchronous_file_mut().readiness();
    assert_eq!(
        readiness.events(ReadyEvents::READ),
        Ok((ReadyEvents::READ, true))
    );
    let mut level = [0xff];
    assert_eq!(file.read(&mut level).await, Ok(1));
    assert_eq!(level, [1]);
    file.close(virtual_file_system).await.unwrap();
}

#[task::test]
async fn outputs_and_unknown_edges_are_rejected() {
    let (_controller, virtual_file_system, mut file) = line(None).await;
    for (direction, edge) in [(OUTPUT, RISING), (INPUT, 4)] {
        assert_eq!(
            configure(&mut file, direction, edge).await,
            Err(Kind::InvalidArgument)
        );
    }
    file.close(virtual_file_system).await.unwrap();
}

#[task::test]
async fn a_release_wakes_the_waiters() {
    let (_controller, virtual_file_system, mut file) = line(None).await;
    configure(&mut file, INPUT, RISING).await.unwrap();
    let mut duplicate = file.duplicate().await.unwrap();

    let (reader_count, reader) = WakeCount::new();
    let mut level = [0xff];
    {
        let mut read = pin!(file.read(&mut level));
        assert!(poll_once(read.as_mut(), &reader).is_pending());

        duplicate.control(RELEASE, &VERSION).await.unwrap();
        assert_eq!(reader_count.count(), 1);
        assert_eq!(
            poll_once(read, &reader),
            Poll::Ready(Err(Kind::DeviceUnavailable))
        );
    }
    duplicate.close(virtual_file_system).await.unwrap();
    file.close(virtual_file_system).await.unwrap();
}

#[task::test]
async fn two_waiting_descriptors_both_wake() {
    let (controller, virtual_file_system, mut file) = line(None).await;
    configure(&mut file, INPUT, RISING).await.unwrap();
    let mut duplicate = file.duplicate().await.unwrap();

    let (first_count, first) = WakeCount::new();
    let (second_count, second) = WakeCount::new();
    let mut level = [0xff];
    let mut other = [0xff];
    {
        let mut read = pin!(file.read(&mut level));
        let mut read_other = pin!(duplicate.read(&mut other));
        assert!(poll_once(read.as_mut(), &first).is_pending());
        assert!(poll_once(read_other.as_mut(), &second).is_pending());

        controller.set_input_level(LINE, PinState::High).unwrap();
        assert_eq!(first_count.count(), 1);
        assert_eq!(second_count.count(), 1);
        // One read takes the event, and the other one waits for the next.
        assert_eq!(poll_once(read_other, &second), Poll::Ready(Ok(1)));
        assert!(poll_once(read.as_mut(), &first).is_pending());

        controller.set_input_level(LINE, PinState::Low).unwrap();
        controller.set_input_level(LINE, PinState::High).unwrap();
        assert_eq!(first_count.count(), 2);
        assert_eq!(poll_once(read, &first), Poll::Ready(Ok(1)));
    }
    duplicate.close(virtual_file_system).await.unwrap();
    file.close(virtual_file_system).await.unwrap();
}

#[task::test]
async fn a_cancelled_read_releases_its_registration() {
    let (_controller, virtual_file_system, mut file) = line(None).await;
    configure(&mut file, INPUT, RISING).await.unwrap();

    let (reader_count, reader) = WakeCount::new();
    // The test holds the counter and the waker.
    assert_eq!(Arc::strong_count(&reader_count), 2);
    let mut level = [0xff];
    {
        let mut read = pin!(file.read(&mut level));
        assert!(poll_once(read.as_mut(), &reader).is_pending());
    }
    assert_eq!(Arc::strong_count(&reader_count), 2);
    file.close(virtual_file_system).await.unwrap();
}

#[task::test]
async fn a_read_that_does_not_wait_keeps_the_waiting_reader() {
    let (controller, virtual_file_system, mut file) = line(None).await;
    configure(&mut file, INPUT, RISING).await.unwrap();
    let mut duplicate = file.duplicate().await.unwrap();

    let (reader_count, reader) = WakeCount::new();
    let mut level = [0xff];
    {
        let mut read = pin!(file.read(&mut level));
        assert!(poll_once(read.as_mut(), &reader).is_pending());

        assert_eq!(
            duplicate.as_synchronous_file_mut().read(&mut [0]),
            Err(Kind::WouldBlock)
        );
        controller.set_input_level(LINE, PinState::High).unwrap();
        assert_eq!(reader_count.count(), 1);
        assert_eq!(poll_once(read, &reader), Poll::Ready(Ok(1)));
    }
    duplicate.close(virtual_file_system).await.unwrap();
    file.close(virtual_file_system).await.unwrap();
}
