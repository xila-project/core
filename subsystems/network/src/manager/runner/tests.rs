use alloc::{boxed::Box, sync::Arc as StandardArc, task::Wake, vec};
use core::{
    future::poll_fn,
    pin::pin,
    task::{Context, Waker},
};
use embassy_futures::block_on;
use file_system::{ControlCommand, DirectBaseOperations};
use portable_atomic::{AtomicU32, Ordering};
use shared::AnyByLayout;
use smoltcp::{
    phy::{Loopback, Medium},
    socket::tcp,
    wire::{IpCidr, Ipv4Address},
};
use std::sync::mpsc::{self, Sender};

use super::{Arc, Duration, Stack, StackRunner, WakeSignal};
use crate::{
    Port, SET_STATE, SocketContext, TcpSocket,
    manager::{Manager, device::NetworkDevice, stack::StackInner},
};

const ADDRESS: [u8; 4] = [127, 0, 0, 1];
const PORT: Port = Port::from_inner(51020);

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

struct WakeSender(Sender<()>);

impl WakeSender {
    #[allow(clippy::disallowed_types, reason = "Wake requires the standard Arc")]
    fn waker(sender: Sender<()>) -> Waker {
        Waker::from(StandardArc::new(Self(sender)))
    }
}

#[allow(clippy::disallowed_types, reason = "Wake requires the standard Arc")]
impl Wake for WakeSender {
    fn wake(self: StandardArc<Self>) {
        let _ = self.0.send(());
    }
}

fn setup() -> (Stack, StackRunner<Loopback>, &'static Clock) {
    let clock = Box::leak(Box::new(Clock::default()));
    let time_manager = Box::leak(Box::new(time::Manager::with_clock(clock)));
    let mut device = Loopback::new(Medium::Ip);
    let mut inner = StackInner::new(
        "test",
        &mut device,
        crate::LoopbackControllerDevice,
        1,
        crate::get_smoltcp_time(time_manager),
        time_manager,
    );
    inner.interface.update_ip_addrs(|addresses| {
        addresses
            .push(IpCidr::new(Ipv4Address::from(ADDRESS).into(), 8))
            .unwrap();
    });
    let signal = WakeSignal::default();
    let stack = Stack::new(inner, signal.clone());
    let runner = StackRunner::new(stack.clone(), device, signal);
    (stack, runner, clock)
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

#[task::test]
async fn disabling_replaces_the_periodic_timer_with_a_signal_wait() {
    crate::tests::initialize().await;
    let (stack, mut runner, _) = setup();
    let polls = Arc::new(AtomicU32::new(0));
    let finished = WakeSignal::default();
    let (task, _) = crate::tests::task_manager()
        .spawn_send(task::Manager::ROOT_TASK_IDENTIFIER, "Test runner", None, {
            let polls = polls.clone();
            let finished = finished.clone();
            move |_| async move {
                let mut run = pin!(runner.run());
                let count_polls = poll_fn(|context| {
                    polls.fetch_add(1, Ordering::Relaxed);
                    run.as_mut().poll(context).map(|_| ())
                });
                embassy_futures::select::select(finished.wait(), count_polls).await;
            }
        })
        .unwrap();

    let limit = Duration::from_secs(2);
    let running = async {
        while polls.load(Ordering::Relaxed) < 2 {
            task::sleep(Duration::from_millis(5)).await;
        }
    };
    assert!(matches!(
        embassy_futures::select::select(running, task::sleep(limit)).await,
        embassy_futures::select::Either::First(())
    ));
    set_enabled(&stack, false);

    // Allow the last timer armed while enabled to expire.
    task::sleep(Duration::from_millis(100)).await;
    let disabled_polls = polls.load(Ordering::Relaxed);
    task::sleep(Duration::from_millis(100)).await;
    let final_polls = polls.load(Ordering::Relaxed);
    finished.signal(());
    task.join().await;
    assert_eq!(disabled_polls, final_polls);
}

#[test]
fn enabling_wakes_the_waiting_runner() {
    let (stack, mut runner, _) = setup();
    set_enabled(&stack, false);
    let (sender, receiver) = mpsc::channel();
    let waker = WakeSender::waker(sender);
    let mut run = pin!(runner.run());
    assert!(
        run.as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );

    set_enabled(&stack, true);
    assert_eq!(receiver.try_recv(), Ok(()));
}

#[task::test]
async fn a_link_change_and_a_new_socket_each_wake_a_disabled_runner() {
    let source = crate::tests::initialize().await;
    let manager = Manager::new(
        source.task_manager,
        source.virtual_file_system,
        source.time_manager,
        source.random_device,
    );
    let (stack, mut runner, _) = setup();
    manager.stacks.write().await.push(stack.clone());
    set_enabled(&stack, false);
    let (sender, receiver) = mpsc::channel();
    let waker = WakeSender::waker(sender);
    let mut context = Context::from_waker(&waker);
    let mut run = pin!(runner.run());
    assert!(run.as_mut().poll(&mut context).is_pending());

    manager.notify_link_change("test").await.unwrap();
    assert_eq!(receiver.try_recv(), Ok(()));
    assert!(run.as_mut().poll(&mut context).is_pending());

    let _socket = manager
        .new_tcp_socket(128, 128, Some("test"))
        .await
        .unwrap();
    assert_eq!(receiver.try_recv(), Ok(()));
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
    let outcome =
        embassy_futures::select::select(result, task::sleep(Duration::from_secs(2))).await;
    assert!(matches!(
        outcome,
        embassy_futures::select::Either::First(Ok(()))
    ));
}

#[task::test]
async fn disabling_with_a_pending_connection_keeps_the_request() {
    let (stack, mut runner, _) = setup();
    let listener = socket(&stack);
    block_on(listener.with_mutable(|socket| socket.listen(PORT.into_inner()).unwrap()));
    let mut client = socket(&stack);
    let mut connect = pin!(client.connect(ADDRESS, PORT));
    let mut context = Context::from_waker(Waker::noop());

    // Queue the request before disable. Both signals arrive before the first
    // runner poll and can coalesce.
    assert!(connect.as_mut().poll(&mut context).is_pending());
    set_enabled(&stack, false);
    {
        let mut run = pin!(runner.run());
        assert!(run.as_mut().poll(&mut context).is_pending());
        assert!(connect.as_mut().poll(&mut context).is_pending());
    }

    set_enabled(&stack, true);
    finish_connection(&mut runner, connect).await;
}

#[task::test]
async fn disabling_an_open_connection_keeps_its_retirement_deadline() {
    let (stack, mut runner, clock) = setup();
    let listener = socket(&stack);
    block_on(listener.with_mutable(|socket| socket.listen(PORT.into_inner()).unwrap()));
    let mut client = socket(&stack);
    finish_connection(&mut runner, client.connect(ADDRESS, PORT)).await;

    set_enabled(&stack, false);
    assert_eq!(
        client.with(tcp::Socket::state).await,
        tcp::State::Established
    );
    // The runner waits with no timer. The drop must wake it.
    let (sender, receiver) = mpsc::channel();
    let waker = WakeSender::waker(sender);
    let mut context = Context::from_waker(&waker);
    {
        let mut run = pin!(runner.run());
        assert!(run.as_mut().poll(&mut context).is_pending());
        assert_eq!(receiver.try_recv(), Err(mpsc::TryRecvError::Empty));
        drop(client);
        assert_eq!(receiver.try_recv(), Ok(()));
    }

    // 10 ms before the retirement deadline, the runner arms a timer for it.
    clock.0.store(14_990_000, Ordering::Relaxed);
    let count = || stack.with(|inner| inner.sockets.iter().count());
    let reaped = async {
        task::sleep(Duration::from_millis(50)).await;
        assert_eq!(count().await, 2);
        clock.0.store(15_000_000, Ordering::Relaxed);
        while count().await != 1 {
            task::sleep(Duration::from_millis(5)).await;
        }
    };
    let outcome =
        embassy_futures::select::select3(runner.run(), reaped, task::sleep(Duration::from_secs(2)))
            .await;
    assert!(matches!(
        outcome,
        embassy_futures::select::Either3::Second(())
    ));
}
