#![cfg(all(target_os = "linux", feature = "uart"))]
#![allow(clippy::disallowed_types, reason = "The host test counts task wakeups")]
//! UART device nodes: a loopback pair is mounted as `/devices/uart/loop0` and
//! `/devices/uart/loop1` and driven through the VFS `File` API and control
//! commands.

extern crate alloc;

mod support;

use core::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};
use file_system::{AccessFlags, ControlCommand, Flags, StateFlags};
use shared::AnyByLayout;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::task::Wake;
use virtual_file_system::File;

use device::uart::{
    ConfigAbi, DRAIN, FLOW_CONTROL_RTS_CTS, FLOW_CONTROL_XON_XOFF, FLUSH_RX, FLUSH_TX, GET_CONFIG,
    PARITY_EVEN, SET_CONFIG, VersionAbi,
};
use drivers_peripherals::uart::mount_uart;
use io_error::Kind;
use peripherals::uart::{Capabilities, Error as UartError, LoopbackEndpoint, LoopbackUart};
use support::{initialize, open};

fn capabilities() -> Capabilities {
    Capabilities {
        min_baud_rate: 9_600,
        max_baud_rate: 921_600,
        data_five: true,
        data_six: true,
        data_seven: true,
        data_eight: true,
        stop_two: true,
        parity_even: true,
        parity_odd: true,
        rts_cts: true,
        xon_xoff: false,
    }
}

fn loopback_pair() -> [LoopbackEndpoint<'static, 4>; 2] {
    Box::leak(Box::new(LoopbackUart::new(capabilities()))).endpoints()
}

#[derive(Default)]
struct WakeCount(AtomicUsize);

impl WakeCount {
    fn take(&self) -> usize {
        self.0.swap(0, Ordering::Relaxed)
    }
}

impl Wake for WakeCount {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

fn version() -> VersionAbi {
    VersionAbi { version: 1 }
}

#[task::test]
async fn loopback_ends_are_mounted_and_exchange_bytes_through_plain_file_io() {
    let (task, vfs) = initialize().await;

    let [end0, end1] = loopback_pair();

    mount_uart(vfs, task, "loop0", end0).await.unwrap();
    mount_uart(vfs, task, "loop1", end1).await.unwrap();

    let mut sender = open(vfs, task, "/devices/uart/loop0").await.unwrap();
    let mut receiver = open(vfs, task, "/devices/uart/loop1").await.unwrap();

    // A second opening of the same node is refused while the first is held.
    assert_eq!(
        open(vfs, task, "/devices/uart/loop0").await.err(),
        Some(Kind::ResourceBusy)
    );

    assert_eq!(sender.write(b"ping").await.unwrap(), 4);
    sender.flush().await.unwrap();

    let mut buffer = [0u8; 8];
    let count = receiver.read(&mut buffer).await.unwrap();
    assert_eq!(&buffer[..count], b"ping");

    receiver
        .as_synchronous_file_mut()
        .set_state(StateFlags::NonBlocking)
        .unwrap();
    // Nothing is left, so a non-blocking read returns immediately.
    assert_eq!(
        receiver.read(&mut buffer).await.err(),
        Some(Kind::WouldBlock)
    );

    // Reverse direction.
    assert_eq!(receiver.write(b"pong").await.unwrap(), 4);
    let count = sender.read(&mut buffer).await.unwrap();
    assert_eq!(&buffer[..count], b"pong");

    sender.close(vfs).await.unwrap();
    receiver.close(vfs).await.unwrap();

    // Mounting the same name twice is refused.
    let [spare_end, _] = loopback_pair();
    assert!(mount_uart(vfs, task, "loop0", spare_end).await.is_err());
}

#[task::test]
async fn configuration_round_trips_through_control_and_rejects_bad_values() {
    let (task, vfs) = initialize().await;

    let [end0, _end1] = loopback_pair();
    mount_uart(vfs, task, "cfg0", end0).await.unwrap();

    let mut file = open(vfs, task, "/devices/uart/cfg0").await.unwrap();

    let default = file.control(GET_CONFIG, &version()).await.unwrap();
    assert_eq!(default.baud_rate, 115_200);
    assert_eq!(default.data_bits, 8);
    assert_eq!(default.stop_bits, 1);
    assert_eq!(default.parity, 0);
    assert_eq!(default.flow_control, 0);

    let requested = ConfigAbi {
        version: 1,
        baud_rate: 57_600,
        data_bits: 7,
        stop_bits: 2,
        parity: PARITY_EVEN,
        flow_control: FLOW_CONTROL_RTS_CTS,
    };
    assert_eq!(
        file.control(SET_CONFIG, &requested).await.unwrap(),
        version()
    );
    assert_eq!(
        file.control(GET_CONFIG, &version()).await.unwrap(),
        requested
    );

    // A setting the driver cannot express leaves the configuration unchanged.
    let unsupported = ConfigAbi {
        flow_control: FLOW_CONTROL_XON_XOFF,
        ..requested
    };
    assert_eq!(
        file.control(SET_CONFIG, &unsupported).await.err(),
        Some(Kind::Unsupported)
    );
    assert_eq!(
        file.control(GET_CONFIG, &version()).await.unwrap(),
        requested
    );

    // Unknown enum codes and unknown ABI versions are invalid parameters.
    let bad_parity = ConfigAbi {
        parity: 9,
        ..requested
    };
    assert_eq!(
        file.control(SET_CONFIG, &bad_parity).await.err(),
        Some(Kind::InvalidArgument)
    );
    let bad_version = ConfigAbi {
        version: 2,
        ..requested
    };
    assert_eq!(
        file.control(SET_CONFIG, &bad_version).await.err(),
        Some(Kind::InvalidArgument)
    );
    assert_eq!(
        file.control(GET_CONFIG, &VersionAbi { version: 2 })
            .await
            .err(),
        Some(Kind::InvalidArgument)
    );

    // Queue flushes are accepted with a matching version.
    assert_eq!(file.control(FLUSH_RX, &version()).await.unwrap(), version());
    assert_eq!(file.control(FLUSH_TX, &version()).await.unwrap(), version());

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn read_write_and_drain_wait_for_progress() {
    let (task, vfs) = initialize().await;
    let [end0, end1] = loopback_pair();
    mount_uart(vfs, task, "wait0", end0).await.unwrap();
    mount_uart(vfs, task, "wait1", end1).await.unwrap();

    let mut sender = open(vfs, task, "/devices/uart/wait0").await.unwrap();
    let mut receiver = open(vfs, task, "/devices/uart/wait1").await.unwrap();
    let mut buffer = [0; 4];
    let wakes = Arc::new(WakeCount::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    {
        let mut read = pin!(receiver.read(&mut buffer));
        assert_eq!(read.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(sender.write(b"abcd").await.unwrap(), 4);
        assert_eq!(wakes.take(), 1);
        assert_eq!(read.as_mut().poll(&mut context), Poll::Ready(Ok(4)));
    }
    assert_eq!(&buffer, b"abcd");

    assert_eq!(sender.write(b"efgh").await.unwrap(), 4);
    assert_eq!(sender.write(b"ijkl").await.unwrap(), 4);
    sender
        .as_synchronous_file_mut()
        .set_state(StateFlags::NonBlocking)
        .unwrap();
    assert_eq!(sender.write(b"m").await, Err(Kind::WouldBlock));
    assert_eq!(
        sender.control(DRAIN, &version()).await,
        Err(Kind::WouldBlock)
    );

    sender
        .as_synchronous_file_mut()
        .set_state(StateFlags::empty())
        .unwrap();
    {
        let mut write = pin!(sender.write(b"m"));
        assert_eq!(write.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(receiver.read(&mut buffer).await.unwrap(), 4);
        assert_eq!(wakes.take(), 1);
        assert_eq!(write.as_mut().poll(&mut context), Poll::Ready(Ok(1)));
    }
    assert_eq!(&buffer, b"efgh");
    assert_eq!(
        sender.control(DRAIN, &VersionAbi { version: 2 }).await,
        Err(Kind::InvalidArgument)
    );
    sender.flush().await.unwrap();

    let request = version();
    let mut output = VersionAbi::default();
    {
        let mut drain = pin!(sender.control_raw(
            DRAIN::IDENTIFIER,
            AnyByLayout::from(&request),
            AnyByLayout::from_mutable(&mut output),
        ));
        assert_eq!(drain.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(receiver.read(&mut buffer).await.unwrap(), 4);
        assert_eq!(wakes.take(), 1);
        assert_eq!(drain.as_mut().poll(&mut context), Poll::Ready(Ok(())));
    }
    assert_eq!(output, request);
    assert_eq!(&buffer, b"ijkl");
    assert_eq!(receiver.read(&mut buffer).await.unwrap(), 1);
    assert_eq!(buffer[0], b'm');

    sender.close(vfs).await.unwrap();
    receiver.close(vfs).await.unwrap();
}

#[task::test]
async fn cancelled_waits_release_wakers_and_keep_queued_bytes() {
    let (task, vfs) = initialize().await;
    let [end0, end1] = loopback_pair();
    mount_uart(vfs, task, "cancel0", end0).await.unwrap();
    mount_uart(vfs, task, "cancel1", end1).await.unwrap();
    let mut sender = open(vfs, task, "/devices/uart/cancel0").await.unwrap();
    let mut receiver = open(vfs, task, "/devices/uart/cancel1").await.unwrap();
    let wakes = Arc::new(WakeCount::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    let mut buffer = [0; 4];

    {
        let mut read = pin!(receiver.read(&mut buffer));
        assert_eq!(read.as_mut().poll(&mut context), Poll::Pending);
    }
    assert_eq!(sender.write(b"abcd").await.unwrap(), 4);
    assert_eq!(wakes.take(), 0);
    assert_eq!(sender.write(b"efgh").await.unwrap(), 4);
    let request = version();
    {
        let mut drain = pin!(sender.control(DRAIN, &request));
        assert_eq!(drain.as_mut().poll(&mut context), Poll::Pending);
    }
    assert_eq!(receiver.read(&mut buffer).await.unwrap(), 4);
    assert_eq!(&buffer, b"abcd");
    assert_eq!(wakes.take(), 0);
    assert_eq!(receiver.read(&mut buffer).await.unwrap(), 4);
    assert_eq!(&buffer, b"efgh");

    sender.close(vfs).await.unwrap();
    receiver.close(vfs).await.unwrap();
}

#[task::test]
async fn the_node_stays_exclusive_until_the_last_duplicate_closes() {
    let (task, vfs) = initialize().await;
    let [endpoint, _peer] = loopback_pair();
    mount_uart(vfs, task, "shared", endpoint).await.unwrap();
    let path = "/devices/uart/shared";

    for original_closes_first in [true, false] {
        let original = open(vfs, task, path).await.unwrap();
        let duplicate = original.duplicate().await.unwrap();
        let second_duplicate = duplicate.duplicate().await.unwrap();
        assert_eq!(open(vfs, task, path).await.err(), Some(Kind::ResourceBusy));

        let mut files = [original, duplicate, second_duplicate];
        if !original_closes_first {
            files.reverse();
        }
        let [first, second, mut last] = files;

        for file in [first, second] {
            file.close(vfs).await.unwrap();
            assert_eq!(open(vfs, task, path).await.err(), Some(Kind::ResourceBusy));
        }
        // The descriptor that remains still does input and output.
        assert_eq!(last.write(b"x").await, Ok(1));
        last.close(vfs).await.unwrap();
    }

    open(vfs, task, path)
        .await
        .unwrap()
        .close(vfs)
        .await
        .unwrap();
}

#[task::test]
async fn a_duplicate_cannot_replace_the_receive_waiter() {
    let (task, vfs) = initialize().await;
    let pair = Box::leak(Box::new(LoopbackUart::<4>::new(capabilities())));
    let [endpoint, _] = pair.endpoints();
    let [mut injector, _] = pair.endpoints();
    mount_uart(vfs, task, "duplicate", endpoint).await.unwrap();

    let mut file = File::open(
        vfs,
        task,
        "/devices/uart/duplicate",
        Flags::new(AccessFlags::READ_WRITE, None, Some(StateFlags::NonBlocking)),
    )
    .await
    .unwrap();
    let mut buffer = [0; 1];
    assert_eq!(file.read(&mut buffer).await, Err(Kind::WouldBlock));
    file.as_synchronous_file_mut()
        .set_state(StateFlags::empty())
        .unwrap();

    let mut duplicate = file.duplicate().await.unwrap();
    let wakes = Arc::new(WakeCount::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    {
        let mut read = pin!(file.read(&mut buffer));
        assert_eq!(read.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(duplicate.read(&mut [0]).await, Err(Kind::ResourceBusy));

        duplicate
            .as_synchronous_file_mut()
            .set_state(StateFlags::NonBlocking)
            .unwrap();
        assert_eq!(duplicate.read(&mut [0]).await, Err(Kind::WouldBlock));
        injector.inject_rx_error(UartError::Framing);
        assert_eq!(wakes.take(), 1);
        assert_eq!(
            read.as_mut().poll(&mut context),
            Poll::Ready(Err(Kind::InputOutput))
        );
    }
    duplicate.close(vfs).await.unwrap();
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn discard_wakes_drain_and_drain_requires_write_access() {
    let (task, vfs) = initialize().await;
    let [end0, end1] = loopback_pair();
    mount_uart(vfs, task, "discard0", end0).await.unwrap();
    mount_uart(vfs, task, "discard1", end1).await.unwrap();
    let mut sender = open(vfs, task, "/devices/uart/discard0").await.unwrap();
    let mut duplicate = sender.duplicate().await.unwrap();
    let mut receiver = File::open(
        vfs,
        task,
        "/devices/uart/discard1",
        Flags::new(AccessFlags::Read, None, Some(StateFlags::NonBlocking)),
    )
    .await
    .unwrap();

    let request = version();
    assert_eq!(
        receiver.control(DRAIN, &request).await,
        Err(Kind::BadDescriptor)
    );
    assert_eq!(sender.write(b"abcd").await.unwrap(), 4);
    assert_eq!(sender.write(b"efgh").await.unwrap(), 4);

    let wakes = Arc::new(WakeCount::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    {
        let mut drain = pin!(sender.control(DRAIN, &request));
        assert_eq!(drain.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(duplicate.control(FLUSH_TX, &request).await, Ok(request));
        assert_eq!(wakes.take(), 1);
        assert_eq!(drain.as_mut().poll(&mut context), Poll::Ready(Ok(request)));
    }
    let mut buffer = [0; 4];
    assert_eq!(receiver.read(&mut buffer).await.unwrap(), 4);
    assert_eq!(&buffer, b"abcd");
    assert_eq!(receiver.read(&mut buffer).await, Err(Kind::WouldBlock));

    duplicate.close(vfs).await.unwrap();
    sender.close(vfs).await.unwrap();
    receiver.close(vfs).await.unwrap();
}
