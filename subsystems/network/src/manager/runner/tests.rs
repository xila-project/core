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
    DirectSynchronousOperations, MountOperations,
};
use portable_atomic::{AtomicBool, AtomicU32, Ordering};
use shared::AnyByLayout;
use smoltcp::{
    phy::{Device, DeviceCapabilities, FaultInjector, Loopback, Medium},
    socket::{Socket, tcp},
    time::Instant,
    wire::{
        IpCidr, IpProtocol, Ipv4Address, Ipv4Packet, Ipv4Repr, TcpControl, TcpPacket, TcpRepr,
        TcpSeqNumber,
    },
};

use super::{Duration, Stack, StackRunner, WakeSignal};
use crate::{
    IS_LINK_UP, IpListenEndpoint, Port, SET_STATE, SocketContext, TcpSocket,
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

/// Keep the stack and its timers running while the link drops every packet.
struct LinkLoopback {
    device: FaultInjector<Loopback>,
    link: &'static Link,
}

impl Device for LinkLoopback {
    type RxToken<'a> = <FaultInjector<Loopback> as Device>::RxToken<'a>;
    type TxToken<'a> = <FaultInjector<Loopback> as Device>::TxToken<'a>;

    fn capabilities(&self) -> DeviceCapabilities {
        self.device.capabilities()
    }

    fn receive(&mut self, now: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        self.device.set_drop_chance(self.drop_chance());
        self.device.receive(now)
    }

    fn transmit(&mut self, now: Instant) -> Option<Self::TxToken<'_>> {
        self.device.set_drop_chance(self.drop_chance());
        self.device.transmit(now)
    }
}

impl LinkLoopback {
    fn drop_chance(&self) -> u8 {
        if self.link.up.load(Ordering::Relaxed) {
            0
        } else {
            100
        }
    }
}

/// An enabled loopback interface with its link up.
fn setup() -> (Stack, StackRunner<Loopback>, &'static Link, &'static Clock) {
    setup_with_device(|_| Loopback::new(Medium::Ip))
}

fn setup_with_device<D: Device + 'static>(
    make_device: impl FnOnce(&'static Link) -> D,
) -> (Stack, StackRunner<D>, &'static Link, &'static Clock) {
    let clock = Box::leak(Box::new(Clock::default()));
    let time_manager = Box::leak(Box::new(time::Manager::with_clock(clock)));
    let signal = WakeSignal::default();
    let link = Box::leak(Box::new(Link {
        up: AtomicBool::new(true),
        queries: AtomicU32::new(0),
        signal_on_query: AtomicBool::new(false),
        signal: signal.clone(),
    }));
    let mut device = make_device(link);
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

/// A socket without a time limit.
fn socket(stack: &Stack) -> TcpSocket {
    let socket = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0; 128]),
        tcp::SocketBuffer::new(vec![0; 128]),
    );
    add_socket(stack, socket)
}

fn add_socket(stack: &Stack, socket: tcp::Socket<'static>) -> TcpSocket {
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
    finish_operation(&mut pin!(runner.run()), connection)
        .await
        .unwrap();
}

async fn finish_operation<T>(
    run: &mut Pin<&mut impl Future>,
    operation: impl Future<Output = T>,
) -> T {
    let mut operation = pin!(operation);
    let result = poll_fn(|context| {
        assert!(run.as_mut().poll(context).is_pending());
        operation.as_mut().poll(context)
    });
    let outcome = select(result, task::sleep(Duration::from_secs(2))).await;
    let Either::First(result) = outcome else {
        panic!("TCP operation did not finish within two seconds");
    };
    result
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

/// The clock stands still, so the address request for the silent host keeps its rate limit
/// during the whole test.
#[task::test]
async fn a_silent_host_does_not_delay_a_connection_to_another_host() {
    let (stack, mut runner, _, _) = setup_with_device(|_| Loopback::new(Medium::Ethernet));
    let mut silent = socket(&stack);
    let mut silent_connect = pin!(silent.connect([127, 0, 0, 3], PORT));
    let mut context = Context::from_waker(Waker::noop());
    assert!(silent_connect.as_mut().poll(&mut context).is_pending());
    let mut run = pin!(runner.run());
    polls_during(&mut run, Duration::from_millis(50)).await;

    let listener = socket(&stack);
    listener
        .with_mutable(|socket| socket.listen(PORT.into_inner()).unwrap())
        .await;
    let mut client = socket(&stack);
    finish_operation(&mut run, client.connect(ADDRESS, PORT))
        .await
        .unwrap();
    assert!(silent_connect.as_mut().poll(&mut context).is_pending());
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

#[task::test]
async fn tcp_read_times_out_on_link_loss_and_new_connection_works_after_return() {
    use io_error::Kind;

    let (stack, mut runner, link, clock) = setup_with_device(|link| LinkLoopback {
        device: FaultInjector::new(Loopback::new(Medium::Ip), 1),
        link,
    });
    let mut listener = socket(&stack);
    listener
        .with_mutable(|socket| socket.listen(PORT.into_inner()).unwrap())
        .await;
    let mut client = socket(&stack);
    let mut run = pin!(runner.run());
    assert_eq!(
        finish_operation(
            &mut run,
            embassy_futures::join::join(
                listener.accept(Some(ADDRESS), PORT),
                client.connect(ADDRESS, PORT),
            ),
        )
        .await,
        (Ok(()), Ok(()))
    );
    client
        .set_timeout(Some(Duration::from_millis(200).into()))
        .await;
    // Unacknowledged data starts the established socket's TCP timeout.
    assert_eq!(client.write(b"request").await, Ok(7));
    let mut reply = [0; 5];
    let mut read = pin!(client.read(&mut reply));
    let mut context = Context::from_waker(Waker::noop());
    assert!(read.as_mut().poll(&mut context).is_pending());

    link.up.store(false, Ordering::Relaxed);
    // Poll once while the clock is still at zero so the send attempt starts
    // the deadline and the test device drops the packet.
    poll_fn(|context| {
        assert!(run.as_mut().poll(context).is_pending());
        assert!(read.as_mut().poll(context).is_pending());
        Poll::Ready(())
    })
    .await;
    clock.0.store(200_000, Ordering::Relaxed);
    assert_eq!(
        finish_operation(&mut run, read).await,
        Err(Kind::ConnectionReset)
    );

    link.up.store(true, Ordering::Relaxed);
    let port = Port::from_inner(51021);
    let mut listener = socket(&stack);
    listener
        .with_mutable(|socket| socket.listen(port.into_inner()).unwrap())
        .await;
    let mut client = socket(&stack);
    assert_eq!(
        finish_operation(
            &mut run,
            embassy_futures::join::join(
                listener.accept(Some(ADDRESS), port),
                client.connect(ADDRESS, port),
            ),
        )
        .await,
        (Ok(()), Ok(()))
    );
    assert_eq!(listener.write(b"reply").await, Ok(5));
    let mut reply = [0; 5];
    assert_eq!(
        finish_operation(&mut run, client.read(&mut reply)).await,
        Ok(5)
    );
    assert_eq!(&reply, b"reply");
}

#[task::test]
async fn a_flush_ends_when_the_time_limit_expires_on_a_lost_network() {
    // Ethernet, so that the reset packet needs a neighbor that no longer answers.
    let (stack, mut runner, link, clock) = setup_with_device(|link| LinkLoopback {
        device: FaultInjector::new(Loopback::new(Medium::Ethernet), 1),
        link,
    });
    let listener = socket(&stack);
    listener
        .with_mutable(|socket| socket.listen(PORT.into_inner()).unwrap())
        .await;
    let mut client = socket(&stack);
    let mut run = pin!(runner.run());
    finish_operation(&mut run, client.connect(ADDRESS, PORT))
        .await
        .unwrap();
    client
        .set_timeout(Some(Duration::from_millis(200).into()))
        .await;
    link.up.store(false, Ordering::Relaxed);
    // The neighbor entry of smoltcp lives 60 seconds.
    clock.0.store(61_000_000, Ordering::Relaxed);
    assert_eq!(client.write(b"request").await, Ok(7));
    polls_during(&mut run, Duration::from_millis(50)).await;
    clock.0.store(63_000_000, Ordering::Relaxed);
    stack.wake_runner();

    assert_eq!(
        finish_operation(&mut run, client.flush()).await,
        Err(io_error::Kind::ConnectionReset)
    );
}

/// Without a time limit, the reset of an abort can still leave, so `flush` waits for it.
#[task::test]
async fn a_flush_after_an_abort_without_a_time_limit_waits_for_the_reset() {
    let (stack, mut runner, _, _) = setup();
    let listener = socket(&stack);
    listener
        .with_mutable(|socket| socket.listen(PORT.into_inner()).unwrap())
        .await;
    let mut client = socket(&stack);
    finish_connection(&mut runner, client.connect(ADDRESS, PORT)).await;
    client.with_mutable(|socket| socket.abort()).await;

    let mut flush = pin!(client.flush());
    let mut context = Context::from_waker(Waker::noop());
    assert!(flush.as_mut().poll(&mut context).is_pending());
    let mut run = pin!(runner.run());
    assert_eq!(finish_operation(&mut run, flush).await, Ok(()));
    polls_during(&mut run, Duration::from_millis(50)).await;
    assert_eq!(socket_states(&stack).await[0], tcp::State::Closed);
}

/// Put a segment for the listener in the receive queue of the loopback device.
/// Its source is not an address of the interface, so no answer to a reply follows.
fn send_segment(device: &mut Loopback, control: TcpControl, sequence_number: i32) {
    let source = Ipv4Address::new(127, 0, 0, 2);
    let destination = Ipv4Address::from(ADDRESS);
    let tcp = TcpRepr {
        src_port: 40000,
        dst_port: PORT.into_inner(),
        control,
        seq_number: TcpSeqNumber(sequence_number),
        ack_number: None,
        window_len: 128,
        window_scale: None,
        max_seg_size: None,
        sack_permitted: false,
        sack_ranges: [None; 3],
        timestamp: None,
        payload: &[],
    };
    let ip = Ipv4Repr {
        src_addr: source,
        dst_addr: destination,
        next_header: IpProtocol::Tcp,
        payload_len: tcp.buffer_len(),
        hop_limit: 64,
    };
    let checksums = DeviceCapabilities::default().checksum;
    let token = device.transmit(Instant::ZERO).unwrap();
    smoltcp::phy::TxToken::consume(token, ip.buffer_len() + tcp.buffer_len(), |buffer| {
        let mut packet = Ipv4Packet::new_unchecked(buffer);
        ip.emit(&mut packet, &checksums);
        tcp.emit(
            &mut TcpPacket::new_unchecked(packet.payload_mut()),
            &source.into(),
            &destination.into(),
            &checksums,
        );
    });
}

#[task::test]
async fn a_handshake_without_an_end_does_not_hold_the_listener() {
    let (stack, mut runner, _, clock) = setup();
    let mut listener = socket(&stack);
    listener
        .listen(IpListenEndpoint::new(None, PORT))
        .await
        .unwrap();
    send_segment(&mut runner.device, TcpControl::Syn, 1);
    let mut run = pin!(runner.run());

    polls_during(&mut run, Duration::from_millis(50)).await;
    assert_eq!(socket_states(&stack).await, [tcp::State::SynReceived]);
    clock.0.store(9_999_000, Ordering::Relaxed);
    polls_during(&mut run, Duration::from_millis(50)).await;
    assert_eq!(socket_states(&stack).await, [tcp::State::SynReceived]);

    // The limit starts at the first poll after the SYN, at a clock of zero.
    clock.0.store(10_000_000, Ordering::Relaxed);
    polls_during(&mut run, Duration::from_millis(50)).await;
    assert_eq!(socket_states(&stack).await, [tcp::State::Listen]);

    let mut client = socket(&stack);
    assert_eq!(
        finish_operation(
            &mut run,
            embassy_futures::join::join(
                listener.accept(Some(ADDRESS), PORT),
                client.connect(ADDRESS, PORT),
            ),
        )
        .await,
        (Ok(()), Ok(()))
    );

    // The limit does not apply to the established connection.
    clock.0.store(30_000_000, Ordering::Relaxed);
    polls_during(&mut run, Duration::from_millis(50)).await;
    assert_eq!(socket_states(&stack).await, [tcp::State::Established; 2]);
}

/// A reset ends the handshake, so the next handshake gets the complete limit.
#[task::test]
async fn a_reset_handshake_does_not_shorten_the_next_one() {
    let (stack, mut runner, _, clock) = setup();
    let mut listener = socket(&stack);
    listener
        .listen(IpListenEndpoint::new(None, PORT))
        .await
        .unwrap();

    for (time, control, sequence_number, state) in [
        (0, TcpControl::Syn, 1, tcp::State::SynReceived),
        (1_000_000, TcpControl::Rst, 2, tcp::State::Listen),
        (9_000_000, TcpControl::Syn, 100, tcp::State::SynReceived),
    ] {
        clock.0.store(time, Ordering::Relaxed);
        send_segment(&mut runner.device, control, sequence_number);
        polls_during(&mut pin!(runner.run()), Duration::from_millis(50)).await;
        assert_eq!(socket_states(&stack).await, [state]);
    }

    clock.0.store(10_000_000, Ordering::Relaxed);
    polls_during(&mut pin!(runner.run()), Duration::from_millis(50)).await;
    assert_eq!(socket_states(&stack).await, [tcp::State::SynReceived]);
}

/// Poll `accept` until it waits, then make a connection that it does not see yet.
async fn connection_before_the_next_poll(
    stack: &Stack,
    run: &mut Pin<&mut impl Future>,
    accept: &mut Pin<&mut impl Future<Output = io_error::Result<()>>>,
) -> TcpSocket {
    let mut context = Context::from_waker(Waker::noop());
    assert!(accept.as_mut().poll(&mut context).is_pending());
    let mut client = socket(stack);
    finish_operation(run, client.connect(ADDRESS, PORT))
        .await
        .unwrap();
    // The last segment of the handshake may still be on its way.
    polls_during(run, Duration::from_millis(50)).await;
    assert_eq!(
        socket_states(stack).await,
        [tcp::State::Established, tcp::State::Established]
    );
    client
}

#[task::test]
async fn accept_reports_a_connection_that_its_peer_already_reset() {
    let (stack, mut runner, _, _) = setup();
    let mut listener = socket(&stack);
    let mut run = pin!(runner.run());
    {
        let mut accept = pin!(listener.accept(Some(ADDRESS), PORT));
        let mut client = connection_before_the_next_poll(&stack, &mut run, &mut accept).await;
        client.close_forced().await;
        polls_during(&mut run, Duration::from_millis(50)).await;
        assert_eq!(socket_states(&stack).await[0], tcp::State::Closed);

        assert_eq!(
            finish_operation(&mut run, accept).await,
            Err(io_error::Kind::ConnectionReset)
        );
    }

    // The same socket accepts the next connection.
    let mut client = socket(&stack);
    assert_eq!(
        finish_operation(
            &mut run,
            embassy_futures::join::join(
                listener.accept(Some(ADDRESS), PORT),
                client.connect(ADDRESS, PORT),
            ),
        )
        .await,
        (Ok(()), Ok(()))
    );
}

#[task::test]
async fn accept_keeps_a_connection_that_its_peer_closed_after_a_request() {
    let (stack, mut runner, _, _) = setup();
    let mut listener = socket(&stack);
    let mut run = pin!(runner.run());
    {
        let mut accept = pin!(listener.accept(Some(ADDRESS), PORT));
        let mut client = connection_before_the_next_poll(&stack, &mut run, &mut accept).await;
        assert_eq!(client.write(b"request").await, Ok(7));
        client.close().await;
        polls_during(&mut run, Duration::from_millis(50)).await;
        assert_eq!(socket_states(&stack).await[0], tcp::State::CloseWait);

        assert_eq!(finish_operation(&mut run, accept).await, Ok(()));
    }
    let mut request = [0; 8];
    assert_eq!(listener.read(&mut request).await, Ok(7));
    assert_eq!(listener.read(&mut request).await, Ok(0));
}

/// Return whether the socket ended, whether its reader was woken and whether the hub notified.
#[expect(clippy::disallowed_types, reason = "`Wake` takes an alloc::sync::Arc")]
async fn end_of_a_connection(
    stack: &Stack,
    run: &mut Pin<&mut impl Future>,
    client: &mut TcpSocket,
    end: impl FnOnce(),
) -> (bool, bool, bool) {
    use alloc::{sync::Arc, task::Wake};
    #[derive(Default)]
    struct Flag(AtomicBool);
    impl Wake for Flag {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    polls_during(run, Duration::from_millis(100)).await;
    let (read, hub) = (Arc::new(Flag::default()), Arc::new(Flag::default()));
    let mut buffer = [0; 1];
    {
        let read_waker = read.clone().into();
        let mut reading = pin!(client.read(&mut buffer));
        assert!(
            reading
                .as_mut()
                .poll(&mut Context::from_waker(&read_waker))
                .is_pending()
        );
    }
    let hub_waker: Waker = hub.clone().into();
    let waiter = pin!(file_system::readiness::ReadinessWaiter::default());
    waiter.as_ref().register(&hub_waker).unwrap();
    end();
    stack.wake_runner();
    polls_during(run, Duration::from_millis(1500)).await;
    let ended = client.with(|socket| !socket.is_active()).await;
    (
        ended,
        read.0.load(Ordering::Relaxed),
        hub.0.load(Ordering::Relaxed),
    )
}

#[task::test]
async fn a_removed_address_notifies_the_hub() {
    let (stack, mut runner, _, _) = setup();
    let (mut server, mut client) = (socket(&stack), socket(&stack));
    let mut run = pin!(runner.run());
    let connected = embassy_futures::join::join(
        server.accept(Some(ADDRESS), PORT),
        client.connect(ADDRESS, PORT),
    );
    finish_operation(&mut run, connected).await.1.unwrap();
    let result = end_of_a_connection(&stack, &mut run, &mut client, || {
        block_on(stack.with_mutable_no_wake(|inner| inner.remove_ip_address(0)));
    })
    .await;
    assert_eq!(result, (true, true, true));
}

/// A link that is down gives no transmit token, as the Wi-Fi driver does.
struct SilentLink(Loopback, &'static Link);
impl Device for SilentLink {
    type RxToken<'a> = <Loopback as Device>::RxToken<'a>;
    type TxToken<'a> = <Loopback as Device>::TxToken<'a>;
    fn capabilities(&self) -> DeviceCapabilities {
        self.0.capabilities()
    }
    fn receive(&mut self, now: Instant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        self.1
            .up
            .load(Ordering::Relaxed)
            .then(|| self.0.receive(now))
            .flatten()
    }
    fn transmit(&mut self, now: Instant) -> Option<Self::TxToken<'_>> {
        self.1
            .up
            .load(Ordering::Relaxed)
            .then(|| self.0.transmit(now))
            .flatten()
    }
}

#[task::test]
async fn a_time_limit_without_a_link_notifies_the_hub() {
    let (stack, mut runner, link, clock) =
        setup_with_device(|link| SilentLink(Loopback::new(Medium::Ip), link));
    let (mut server, mut client) = (socket(&stack), socket(&stack));
    client
        .set_timeout(Some(crate::Duration::from_seconds(180)))
        .await;
    client
        .set_keep_alive(Some(crate::Duration::from_seconds(60)))
        .await;
    let mut run = pin!(runner.run());
    let connected = embassy_futures::join::join(
        server.accept(Some(ADDRESS), PORT),
        client.connect(ADDRESS, PORT),
    );
    finish_operation(&mut run, connected).await.1.unwrap();
    let result = end_of_a_connection(&stack, &mut run, &mut client, || {
        link.up.store(false, Ordering::Relaxed);
        clock.0.store(200_000_000, Ordering::Relaxed);
    })
    .await;
    assert_eq!(result, (true, true, true));
}

#[task::test]
async fn accept_refuses_a_connection_that_both_sides_closed() {
    let (stack, mut runner, _, _) = setup();
    let mut listener = socket(&stack);
    let mut run = pin!(runner.run());
    let mut client = {
        let mut accept = pin!(listener.accept(Some(ADDRESS), PORT));
        let client = connection_before_the_next_poll(&stack, &mut run, &mut accept).await;
        assert_eq!(finish_operation(&mut run, accept).await, Ok(()));
        client
    };
    listener.close().await;
    polls_during(&mut run, Duration::from_millis(50)).await;
    client.close().await;
    polls_during(&mut run, Duration::from_millis(50)).await;
    assert_eq!(socket_states(&stack).await[0], tcp::State::TimeWait);

    assert_eq!(
        listener.accept(Some(ADDRESS), PORT).await,
        Err(io_error::Kind::ConnectionReset)
    );
}

/// Move the clock, then let the stack send and receive what is due.
async fn run_at(stack: &Stack, clock: &Clock, run: &mut Pin<&mut impl Future>, seconds: u32) {
    clock.0.store(seconds * 1_000_000, Ordering::Relaxed);
    stack.wake_runner();
    polls_during(run, Duration::from_millis(50)).await;
}

#[task::test]
async fn a_peer_that_disappears_ends_a_read_without_a_limit_of_the_caller() {
    let (stack, mut runner, link, clock) = setup_with_device(|link| LinkLoopback {
        device: FaultInjector::new(Loopback::new(Medium::Ip), 1),
        link,
    });
    let mut server = add_socket(&stack, crate::manager::new_tcp_socket(128, 128));
    let mut client = add_socket(&stack, crate::manager::new_tcp_socket(128, 128));
    let mut run = pin!(runner.run());
    let connected = embassy_futures::join::join(
        server.accept(Some(ADDRESS), PORT),
        client.connect(ADDRESS, PORT),
    );
    assert_eq!(
        finish_operation(&mut run, connected).await,
        (Ok(()), Ok(()))
    );

    link.up.store(false, Ordering::Relaxed);
    run_at(&stack, clock, &mut run, 179).await;
    assert_eq!(socket_states(&stack).await, [tcp::State::Established; 2]);

    run_at(&stack, clock, &mut run, 180).await;
    let (mut server_buffer, mut client_buffer) = ([0; 1], [0; 1]);
    let reads = embassy_futures::join::join(
        server.read(&mut server_buffer),
        client.read(&mut client_buffer),
    );
    assert_eq!(
        finish_operation(&mut run, reads).await,
        (
            Err(io_error::Kind::ConnectionReset),
            Err(io_error::Kind::ConnectionReset)
        )
    );
}

#[task::test]
async fn a_silent_peer_that_answers_keeps_its_connection() {
    let (stack, mut runner, _, clock) = setup();
    // Only the client sends keep-alive packets.
    let mut server = socket(&stack);
    let mut client = add_socket(&stack, crate::manager::new_tcp_socket(128, 128));
    let mut run = pin!(runner.run());
    let connected = embassy_futures::join::join(
        server.accept(Some(ADDRESS), PORT),
        client.connect(ADDRESS, PORT),
    );
    assert_eq!(
        finish_operation(&mut run, connected).await,
        (Ok(()), Ok(()))
    );

    for minute in 1..=10 {
        run_at(&stack, clock, &mut run, minute * 60).await;
    }
    assert_eq!(socket_states(&stack).await, [tcp::State::Established; 2]);
    assert_eq!(server.write(b"reply").await, Ok(5));
    let mut reply = [0; 5];
    assert_eq!(
        finish_operation(&mut run, client.read(&mut reply)).await,
        Ok(5)
    );
}
