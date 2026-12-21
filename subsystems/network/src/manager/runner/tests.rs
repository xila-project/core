//! The tests run in an executor task, because the runner always arms a timer.

use alloc::{boxed::Box, vec, vec::Vec};
use core::{
    future::poll_fn,
    pin::{Pin, pin},
    task::{Context, Poll, Waker},
};
use embassy_futures::{
    block_on,
    select::{Either, select},
};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations,
};
use portable_atomic::{AtomicBool, AtomicU32, Ordering};
use shared::AnyByLayout;
use smoltcp::{
    phy::{Loopback, Medium},
    socket::{Socket, tcp},
    wire::{IpCidr, Ipv4Address},
};

use super::{Duration, Stack, StackRunner, WakeSignal};
use crate::{
    IS_LINK_UP, Port, SET_STATE, SocketContext, TcpSocket,
    manager::{device::NetworkDevice, stack::StackInner},
};

const ADDRESS: [u8; 4] = [127, 0, 0, 1];
const PORT: Port = Port::from_inner(51020);

/// The most polls in 300 ms of a runner that does not poll every 20 ms.
const IDLE_POLLS: u32 = 4;
/// The fewest polls in 400 ms or more of a runner that polls every 20 ms.
const BUSY_POLLS: u32 = 10;

#[derive(Default)]
struct Clock(AtomicU32);

impl time::MonotonicClock for Clock {
    fn now(&self) -> Duration {
        Duration::from_micros(self.0.load(Ordering::Relaxed).into())
    }

    fn resolution(&self) -> Duration {
        Duration::from_micros(1)
    }
}

/// The controller of the test interface.
struct Link {
    up: AtomicBool,
    queries: AtomicU32,
    /// Signal the runner during the next link query. The runner reads the link
    /// state after it polls the stack and before it waits.
    signal_on_query: AtomicBool,
    signal: WakeSignal,
}

struct Controller(&'static Link);

impl DirectBaseOperations for Controller {
    fn read(
        &self,
        _: &mut Context<'_>,
        _: &mut [u8],
        _: file_system::Size,
    ) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }

    fn write(
        &self,
        _: &mut Context<'_>,
        _: &[u8],
        _: file_system::Size,
    ) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(io_error::Kind::Unsupported))
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<io_error::Result<()>> {
        file_system::ready(|| {
            if command != IS_LINK_UP::IDENTIFIER {
                return Err(io_error::Kind::Unsupported);
            }
            self.0.queries.fetch_add(1, Ordering::Relaxed);
            if self.0.signal_on_query.swap(false, Ordering::Relaxed) {
                self.0.signal.signal(());
            }
            *IS_LINK_UP::cast_output(output)? = self.0.up.load(Ordering::Relaxed).into();
            Ok(())
        })
    }
}

impl MountOperations for Controller {}

impl DirectCharacterDevice for Controller {}

/// An enabled loopback interface with its link up.
fn setup() -> (Stack, StackRunner<Loopback>, &'static Link, &'static Clock) {
    let clock = Box::leak(Box::new(Clock::default()));
    let time_manager = Box::leak(Box::new(time::Manager::with_clock(clock)));
    let signal = WakeSignal::default();
    let link = Box::leak(Box::new(Link {
        up: AtomicBool::new(true),
        queries: AtomicU32::new(0),
        signal_on_query: AtomicBool::new(false),
        signal: signal.clone(),
    }));
    let mut device = Loopback::new(Medium::Ip);
    let mut inner = StackInner::new(
        "test",
        &mut device,
        Controller(link),
        1,
        crate::get_smoltcp_time(time_manager),
        time_manager,
    );
    inner.interface.update_ip_addrs(|addresses| {
        addresses
            .push(IpCidr::new(Ipv4Address::from(ADDRESS).into(), 8))
            .unwrap();
    });
    let stack = Stack::new(inner, signal.clone());
    let runner = StackRunner::new(stack.clone(), device, signal);
    (stack, runner, link, clock)
}

fn set_enabled(stack: &Stack, enabled: bool) {
    NetworkDevice::new(stack.clone())
        .control_sync(
            SET_STATE::IDENTIFIER,
            AnyByLayout::from(&u8::from(enabled)),
            AnyByLayout::NONE,
        )
        .unwrap();
}

fn socket(stack: &Stack) -> TcpSocket {
    let socket = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0; 128]),
        tcp::SocketBuffer::new(vec![0; 128]),
    );
    let handle = block_on(stack.with_mutable(|inner| inner.add_socket(socket)));
    TcpSocket::new(SocketContext {
        handle,
        stack: stack.clone(),
        closed: false,
        was_connected: false,
        #[cfg(feature = "transport_layer_security")]
        tls_slot: None,
    })
}

/// The states of the TCP sockets, in the order of their creation.
async fn socket_states(stack: &Stack) -> Vec<tcp::State> {
    stack
        .with(|inner| {
            inner
                .sockets
                .iter()
                .filter_map(|(_, socket)| match socket {
                    Socket::Tcp(socket) => Some(socket.state()),
                    _ => None,
                })
                .collect()
        })
        .await
}

/// Run the runner for `duration` and count its polls. Only the test task polls
/// it, so a runner that waits for a later timer has very few polls.
async fn polls_during(run: &mut Pin<&mut impl Future>, duration: Duration) -> u32 {
    let mut polls = 0;
    let counted = poll_fn(|context| {
        polls += 1;
        assert!(run.as_mut().poll(context).is_pending());
        Poll::<()>::Pending
    });
    select(counted, task::sleep(duration)).await;
    polls
}

async fn finish_connection(
    runner: &mut StackRunner<Loopback>,
    connection: impl Future<Output = io_error::Result<()>>,
) {
    let mut run = pin!(runner.run());
    let mut connection = pin!(connection);
    let result = poll_fn(|context| {
        assert!(run.as_mut().poll(context).is_pending());
        connection.as_mut().poll(context)
    });
    let outcome = select(result, task::sleep(Duration::from_secs(2))).await;
    assert!(matches!(outcome, Either::First(Ok(()))));
}

#[task::test]
async fn a_link_that_is_down_is_polled_once_each_second() {
    let (_stack, mut runner, link, _) = setup();
    link.up.store(false, Ordering::Relaxed);
    let mut run = pin!(runner.run());
    assert!(polls_during(&mut run, Duration::from_millis(300)).await <= IDLE_POLLS);

    // No signal. The runner sees the link within 1 s, then polls every 20 ms.
    link.up.store(true, Ordering::Relaxed);
    assert!(polls_during(&mut run, Duration::from_millis(1500)).await >= BUSY_POLLS);
}

#[task::test]
async fn set_state_wakes_a_disabled_runner() {
    let (stack, mut runner, _, _) = setup();
    set_enabled(&stack, false);
    let mut run = pin!(runner.run());
    assert!(polls_during(&mut run, Duration::from_millis(300)).await <= IDLE_POLLS);

    // This ends before the 1 s timer expires.
    set_enabled(&stack, true);
    assert!(polls_during(&mut run, Duration::from_millis(400)).await >= BUSY_POLLS);

    // Let the last 20 ms timer expire.
    set_enabled(&stack, false);
    polls_during(&mut run, Duration::from_millis(100)).await;
    assert!(polls_during(&mut run, Duration::from_millis(300)).await <= IDLE_POLLS);
}

#[task::test]
async fn a_signal_between_the_check_and_the_wait_is_kept() {
    let (_stack, mut runner, link, _) = setup();
    link.up.store(false, Ordering::Relaxed);
    link.signal_on_query.store(true, Ordering::Relaxed);
    let mut run = pin!(runner.run());

    polls_during(&mut run, Duration::from_millis(300)).await;

    assert_eq!(link.queries.load(Ordering::Relaxed), 2);
}

#[task::test]
async fn a_disabled_interface_processes_no_packets() {
    let (stack, mut runner, _, _) = setup();
    let listener = socket(&stack);
    block_on(listener.with_mutable(|socket| socket.listen(PORT.into_inner()).unwrap()));
    let mut client = socket(&stack);
    let mut connect = pin!(client.connect(ADDRESS, PORT));
    let mut context = Context::from_waker(Waker::noop());
    assert!(connect.as_mut().poll(&mut context).is_pending());
    set_enabled(&stack, false);

    {
        let mut run = pin!(runner.run());
        // A loopback handshake needs three passes.
        for _ in 0..3 {
            stack.wake_runner();
            polls_during(&mut run, Duration::from_millis(20)).await;
        }
    }
    assert_eq!(
        socket_states(&stack).await,
        [tcp::State::Listen, tcp::State::SynSent]
    );

    // The request stays queued.
    set_enabled(&stack, true);
    finish_connection(&mut runner, connect).await;
}

#[task::test]
async fn a_disabled_interface_frees_a_dropped_socket_after_its_deadline() {
    let (stack, mut runner, _, clock) = setup();
    let listener = socket(&stack);
    block_on(listener.with_mutable(|socket| socket.listen(PORT.into_inner()).unwrap()));
    let mut client = socket(&stack);
    finish_connection(&mut runner, client.connect(ADDRESS, PORT)).await;
    set_enabled(&stack, false);

    runner.wake_signal.reset();
    drop(client);
    assert!(runner.wake_signal.signaled());

    let mut run = pin!(runner.run());
    clock.0.store(14_999_999, Ordering::Relaxed);
    polls_during(&mut run, Duration::from_millis(50)).await;
    assert_eq!(socket_states(&stack).await.len(), 2);

    // No signal. The next 1 s timer frees the socket.
    clock.0.store(15_000_000, Ordering::Relaxed);
    polls_during(&mut run, Duration::from_millis(1500)).await;
    assert_eq!(socket_states(&stack).await.len(), 1);
}
