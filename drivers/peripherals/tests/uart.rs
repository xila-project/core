#![cfg(all(target_os = "linux", feature = "uart"))]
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
use file_system::{ControlCommand, StateFlags};
use shared::AnyByLayout;

use device::uart::{
    ConfigAbi, DRAIN, FLOW_CONTROL_RTS_CTS, FLOW_CONTROL_XON_XOFF, FLUSH_RX, FLUSH_TX, GET_CONFIG,
    PARITY_EVEN, SET_CONFIG, VersionAbi,
};
use drivers_peripherals::uart::mount_uart;
use io_error::Kind;
use peripherals::uart::{Capabilities, LoopbackEndpoint, LoopbackUart};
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
    let mut context = Context::from_waker(Waker::noop());
    {
        let mut read = pin!(receiver.read(&mut buffer));
        assert_eq!(read.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(sender.write(b"abcd").await.unwrap(), 4);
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
        assert_eq!(drain.as_mut().poll(&mut context), Poll::Ready(Ok(())));
    }
    assert_eq!(output, request);
    assert_eq!(&buffer, b"ijkl");
    assert_eq!(receiver.read(&mut buffer).await.unwrap(), 1);
    assert_eq!(buffer[0], b'm');

    sender.close(vfs).await.unwrap();
    receiver.close(vfs).await.unwrap();
}
