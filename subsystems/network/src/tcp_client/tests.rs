//! Tests of the TCP client device against a server on the loopback interface.

extern crate std;

use alloc::vec::Vec;
use core::{future::Future, future::poll_fn, task::Poll, time::Duration};

use device::tcp_client::ConnectParameters;
use embassy_futures::select::{Either, select};
use file_system::{AccessFlags, Flags, StateFlags};
use virtual_file_system::File;

use super::*;
use crate::{
    Port,
    tests::{initialize, task_manager, wait_ready},
};

const HOST: [u8; 4] = [127, 0, 0, 1];
/// An address of the loopback network that no interface has: the SYN gets no answer.
const SILENT_HOST: &str = "127.0.0.3";

/// Fail a test that waits too long.
async fn within<T>(future: impl Future<Output = T>) -> T {
    match select(future, task::sleep(Duration::from_secs(20))).await {
        Either::First(value) => value,
        Either::Second(_) => panic!("the test timed out"),
    }
}

async fn device() -> TcpClientDevice {
    TcpClientDevice::new(initialize().await, task_manager())
}

fn open(device: &TcpClientDevice) -> Context {
    let mut context = Context::new_empty();
    device.open(&mut context).unwrap();
    context
}

fn parameters(host: &str, port: u16) -> ConnectParameters {
    ConnectParameters::new(host, port, 10_000).unwrap()
}

/// One probe of `CONNECT`.
fn poll_connect(
    device: &TcpClientDevice,
    context: &mut Context,
    cx: &mut TaskContext<'_>,
    parameters: &ConnectParameters,
) -> Poll<Result<()>> {
    device.control(
        context,
        cx,
        CONNECT::IDENTIFIER,
        AnyByLayout::from(parameters),
        AnyByLayout::from_mutable(&mut ()),
    )
}

async fn connect(
    device: &TcpClientDevice,
    context: &mut Context,
    parameters: &ConnectParameters,
) -> Result<()> {
    poll_fn(|cx| poll_connect(device, context, cx, parameters)).await
}

async fn read(device: &TcpClientDevice, context: &mut Context, buffer: &mut [u8]) -> Result<usize> {
    poll_fn(|cx| device.read(context, cx, buffer, 0)).await
}

async fn write(device: &TcpClientDevice, context: &mut Context, bytes: &[u8]) -> Result<usize> {
    poll_fn(|cx| device.write(context, cx, bytes, 0)).await
}

async fn listen(port: u16) -> TcpSocket {
    let manager = initialize().await;
    let listener = manager.new_tcp_socket(1024, 1024, None).await.unwrap();
    listener
        .with_mutable(|socket| socket.listen(port).unwrap())
        .await;
    listener
}

async fn accept(listener: &mut TcpSocket, port: u16) {
    listener
        .accept(Some(HOST), Port::from_inner(port))
        .await
        .unwrap();
}

/// Open a device and connect it to a new server on `port`.
async fn connected(port: u16) -> (TcpClientDevice, Context, TcpSocket) {
    let device = device().await;
    let mut context = open(&device);
    let mut server = listen(port).await;
    let parameters = parameters("127.0.0.1", port);
    let (result, ()) = embassy_futures::join::join(
        connect(&device, &mut context, &parameters),
        accept(&mut server, port),
    )
    .await;
    result.unwrap();
    (device, context, server)
}

/// Read from the server side until the end of the stream.
async fn read_to_end(server: &mut TcpSocket) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 256];
    loop {
        match server.read(&mut buffer).await.unwrap() {
            0 => return bytes,
            length => bytes.extend_from_slice(&buffer[..length]),
        }
    }
}

#[test]
fn the_command_has_a_stable_number() {
    // WebAssembly applications pass this number to `fd_control`.
    assert_eq!(CONNECT::IDENTIFIER.raw(), 0x8100_7400);
    assert_eq!(core::mem::offset_of!(ConnectParameters, host), 16);
    assert!(ConnectParameters::new(&"a".repeat(241), 1, 1).is_none());
}

#[task::test]
async fn bytes_travel_in_both_directions() {
    within(async {
        let (device, mut context, mut server) = connected(52001).await;

        assert_eq!(write(&device, &mut context, b"request").await, Ok(7));
        assert_eq!(write(&device, &mut context, b"").await, Ok(0));
        let mut buffer = [0; 16];
        assert_eq!(server.read(&mut buffer).await, Ok(7));
        assert_eq!(&buffer[..7], b"request");

        assert_eq!(server.write(b"response").await, Ok(8));
        // Reads that are shorter than the received data.
        let mut bytes = Vec::new();
        while bytes.len() < 8 {
            let length = read(&device, &mut context, &mut buffer[..3]).await.unwrap();
            assert!((1..=3).contains(&length));
            bytes.extend_from_slice(&buffer[..length]);
        }
        assert_eq!(bytes, b"response");

        // A write that is longer than the socket buffer transfers a part.
        let large: Vec<u8> = (0..4096u16).map(|value| value as u8).collect();
        let first = write(&device, &mut context, &large).await.unwrap();
        assert!(first < large.len());
        let (received, ()) = embassy_futures::join::join(read_to_end(&mut server), async {
            let mut sent = first;
            while sent < large.len() {
                sent += write(&device, &mut context, &large[sent..]).await.unwrap();
            }
            // The queued bytes arrive although the node closes now.
            device.close(&mut context).unwrap();
        })
        .await;
        assert_eq!(received, large);
        server.close().await;
    })
    .await;
}

#[task::test]
async fn the_end_of_the_stream_and_a_reset_are_different() {
    within(async {
        let (device, mut context, mut server) = connected(52002).await;
        server.write(b"last").await.unwrap();
        server.close().await;
        let mut buffer = [0; 16];
        assert_eq!(read(&device, &mut context, &mut buffer).await, Ok(4));
        assert_eq!(read(&device, &mut context, &mut buffer).await, Ok(0));
        assert_eq!(read(&device, &mut context, &mut buffer).await, Ok(0));
        device.close(&mut context).unwrap();

        let (device, mut context, mut server) = connected(52003).await;
        server.close_forced().await;
        assert_eq!(
            read(&device, &mut context, &mut buffer).await,
            Err(Kind::ConnectionReset)
        );
        device.close(&mut context).unwrap();
    })
    .await;
}

#[task::test]
async fn a_failed_connection_stays_failed() {
    within(async {
        let device = device().await;
        let mut slow = parameters(SILENT_HOST, 52004);
        slow.timeout_milliseconds = 100;
        // No listener on this port, and a name that no server knows: the
        // loopback interface has no name server.
        for (parameters, expected) in [
            (slow, Some(Kind::TimedOut)),
            (parameters("127.0.0.1", 52005), Some(Kind::ConnectionReset)),
            (parameters("server.invalid", 52006), None),
        ] {
            let mut context = open(&device);
            let error = connect(&device, &mut context, &parameters)
                .await
                .unwrap_err();
            if let Some(expected) = expected {
                assert_eq!(error, expected);
            }
            assert_eq!(
                connect(&device, &mut context, &parameters).await,
                Err(error)
            );
            assert_eq!(read(&device, &mut context, &mut [0]).await, Err(error));
            assert_eq!(write(&device, &mut context, b"x").await, Err(error));
            device.close(&mut context).unwrap();
        }
    })
    .await;
}

#[task::test]
async fn parameters_are_checked_before_a_connection_starts() {
    within(async {
        let device = device().await;
        let mut context = open(&device);
        assert_eq!(
            read(&device, &mut context, &mut [0]).await,
            Err(Kind::NotConnected)
        );
        assert_eq!(
            write(&device, &mut context, b"x").await,
            Err(Kind::NotConnected)
        );

        let valid = parameters("127.0.0.1", 1);
        let invalid: [fn(&mut ConnectParameters); 8] = [
            |value| value.version = 2,
            |value| value.flags = 1 << 1,
            |value| value.reserved = 1,
            |value| value.port = 0,
            |value| value.timeout_milliseconds = 0,
            |value| value.host_length = 0,
            |value| value.host_length = 241,
            |value| value.host[0] = 0xff,
        ];
        for change in invalid {
            let mut parameters = valid;
            change(&mut parameters);
            assert_eq!(
                connect(&device, &mut context, &parameters).await,
                Err(Kind::InvalidArgument)
            );
        }
        let mut encrypted = valid;
        encrypted.flags = CONNECT_TLS;
        assert_eq!(
            connect(&device, &mut context, &encrypted).await,
            Err(Kind::Unsupported)
        );
        // A refused command leaves the opening unused.
        assert_eq!(
            read(&device, &mut context, &mut [0]).await,
            Err(Kind::NotConnected)
        );
        device.close(&mut context).unwrap();
    })
    .await;
}

#[task::test]
async fn closing_ends_a_pending_read_and_a_pending_connection() {
    within(async {
        let (device, mut context, mut server) = connected(52007).await;
        let mut duplicate = device.clone_context(&context).unwrap();
        let mut buffer = [0; 4];
        let pending =
            poll_fn(|cx| Poll::Ready(device.read(&mut context, cx, &mut buffer, 0).is_pending()))
                .await;
        assert!(pending);
        // Another opening keeps the connection.
        device.close(&mut context).unwrap();
        assert_eq!(write(&device, &mut duplicate, b"on").await, Ok(2));
        assert_eq!(server.read(&mut buffer).await, Ok(2));
        let pending =
            poll_fn(|cx| Poll::Ready(device.read(&mut duplicate, cx, &mut buffer, 0).is_pending()))
                .await;
        assert!(pending);
        device.close(&mut duplicate).unwrap();
        assert_eq!(server.read(&mut buffer).await, Ok(0));
        server.close().await;

        let mut context = open(&device);
        let silent = parameters(SILENT_HOST, 52008);
        let pending = poll_fn(|cx| {
            Poll::Ready(poll_connect(&device, &mut context, cx, &silent).is_pending())
        })
        .await;
        assert!(pending);
        let shared = TcpClientDevice::owned(&context).unwrap();
        device.close(&mut context).unwrap();
        // The connection task ends long before the time limit and drops its state.
        while Arc::strong_count(&shared) != 1 {
            task::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}

#[task::test]
async fn two_connections_are_independent() {
    within(async {
        let (first_device, mut first, mut first_server) = connected(52009).await;
        let (second_device, mut second, mut second_server) = connected(52010).await;
        write(&first_device, &mut first, b"one").await.unwrap();
        write(&second_device, &mut second, b"two").await.unwrap();
        let mut buffer = [0; 8];
        assert_eq!(second_server.read(&mut buffer).await, Ok(3));
        assert_eq!(&buffer[..3], b"two");
        assert_eq!(first_server.read(&mut buffer).await, Ok(3));
        assert_eq!(&buffer[..3], b"one");
        first_device.close(&mut first).unwrap();
        assert_eq!(first_server.read(&mut buffer).await, Ok(0));
        second_server.write(b"still").await.unwrap();
        assert_eq!(read(&second_device, &mut second, &mut buffer).await, Ok(5));
        second_device.close(&mut second).unwrap();
        first_server.close().await;
        second_server.close().await;
    })
    .await;
}

const BOTH: ReadyEvents = ReadyEvents::READ.union(ReadyEvents::WRITE);
const ENDED: ReadyEvents = ReadyEvents::ERROR.union(ReadyEvents::HANGUP);

/// Probe one time. The result is also empty while the stack is busy.
fn probe(device: &TcpClientDevice, context: &Context, interests: ReadyEvents) -> ReadyEvents {
    device.readiness(context, interests).unwrap().unwrap()
}

#[task::test]
async fn each_connection_has_its_own_readiness() {
    within(async {
        let (device, mut first, mut first_server) = connected(52012).await;
        let (_, mut second, mut second_server) = connected(52013).await;
        for context in [&first, &second] {
            assert_eq!(
                probe(&device, context, ReadyEvents::READ),
                ReadyEvents::empty()
            );
            assert_eq!(wait_ready(&device, context, BOTH).await, ReadyEvents::WRITE);
        }

        // Data for one connection ends the wait for this connection only.
        let (events, ()) =
            embassy_futures::join::join(wait_ready(&device, &first, ReadyEvents::READ), async {
                task::sleep(Duration::from_millis(50)).await;
                first_server.write(b"data").await.unwrap();
            })
            .await;
        assert_eq!(events, ReadyEvents::READ);
        assert_eq!(
            probe(&device, &second, ReadyEvents::READ),
            ReadyEvents::empty()
        );
        let mut buffer = [0; 8];
        assert_eq!(read(&device, &mut first, &mut buffer).await, Ok(4));
        assert_eq!(
            probe(&device, &first, ReadyEvents::READ),
            ReadyEvents::empty()
        );

        // The server closes its side: a read returns the end of the stream.
        let (events, ()) =
            embassy_futures::join::join(wait_ready(&device, &second, ReadyEvents::READ), async {
                task::sleep(Duration::from_millis(50)).await;
                second_server.close().await;
            })
            .await;
        assert_eq!(events, ReadyEvents::READ);
        assert_eq!(read(&device, &mut second, &mut buffer).await, Ok(0));

        // A reset ends both directions.
        let (events, ()) =
            embassy_futures::join::join(wait_ready(&device, &first, ReadyEvents::READ), async {
                task::sleep(Duration::from_millis(50)).await;
                first_server.close_forced().await;
            })
            .await;
        assert_eq!(events, ReadyEvents::READ | ReadyEvents::HANGUP);
        device.close(&mut first).unwrap();
        device.close(&mut second).unwrap();
    })
    .await;
}

#[task::test]
async fn readiness_follows_the_connection_attempt() {
    within(async {
        let device = device().await;
        let mut context = open(&device);
        assert_eq!(probe(&device, &context, BOTH), BOTH);

        let mut slow = parameters(SILENT_HOST, 52014);
        slow.timeout_milliseconds = 100;
        let pending =
            poll_fn(|cx| Poll::Ready(poll_connect(&device, &mut context, cx, &slow).is_pending()))
                .await;
        assert!(pending);
        assert_eq!(probe(&device, &context, BOTH), ReadyEvents::empty());
        assert_eq!(wait_ready(&device, &context, BOTH).await, BOTH | ENDED);
        device.close(&mut context).unwrap();
    })
    .await;
}

/// Repeat an operation that does not wait, as an application does. It also
/// returns `WouldBlock` while the stack is busy.
async fn retry<R>(mut operation: impl AsyncFnMut() -> Result<R>) -> Result<R> {
    loop {
        match operation().await {
            Err(Kind::WouldBlock) => task::sleep(Duration::from_millis(5)).await,
            result => return result,
        }
    }
}

/// The calls that a WebAssembly application makes: synchronous operations on a
/// mounted node, which return `WouldBlock` instead of waiting.
#[task::test]
async fn a_mounted_node_works_without_blocking() {
    within(async {
        const PORT: u16 = 52011;
        let manager = initialize().await;
        let virtual_file_system = manager.virtual_file_system();
        let task = task::Manager::ROOT_TASK_IDENTIFIER;
        device()
            .await
            .mount(virtual_file_system, task)
            .await
            .unwrap();
        let statistics = virtual_file_system
            .get_statistics_for_task(task, &TcpClientDevice::PATH)
            .await
            .unwrap();
        assert_eq!(statistics.permissions, TcpClientDevice::PERMISSIONS);
        assert_eq!(statistics.group, users::GroupIdentifier::NETWORK_CLIENTS);

        let mut file = File::open(
            virtual_file_system,
            task,
            TcpClientDevice::PATH,
            Flags::new(AccessFlags::READ_WRITE, None, Some(StateFlags::NonBlocking)),
        )
        .await
        .unwrap();
        let mut server = listen(PORT).await;
        let parameters = parameters("127.0.0.1", PORT);
        let mut connect = || {
            file.as_synchronous_file_mut().control_raw(
                CONNECT::IDENTIFIER,
                AnyByLayout::from(&parameters),
                AnyByLayout::from_mutable(&mut ()),
            )
        };
        assert_eq!(connect(), Err(Kind::WouldBlock));
        accept(&mut server, PORT).await;
        loop {
            match connect() {
                Err(Kind::WouldBlock) => task::sleep(Duration::from_millis(5)).await,
                result => break result.unwrap(),
            }
        }

        let mut buffer = [0; 8];
        assert_eq!(file.read(&mut buffer).await, Err(Kind::WouldBlock));
        assert_eq!(retry(async || file.write(b"ask").await).await, Ok(3));
        assert_eq!(server.read(&mut buffer).await, Ok(3));
        server.write(b"answer").await.unwrap();
        let length = retry(async || file.read(&mut buffer).await).await.unwrap();
        assert_eq!(&buffer[..length], b"answer");

        // The probe of the file looks at the connection. It does not keep the connection, and
        // it stays valid after the close.
        let probe = file.as_synchronous_file_mut().readiness();
        assert_eq!(
            probe.events(ReadyEvents::READ),
            Ok((ReadyEvents::empty(), true))
        );

        file.close(virtual_file_system).await.unwrap();
        assert_eq!(
            probe.clone().events(ReadyEvents::READ),
            Ok((ReadyEvents::READ | ENDED, true))
        );
        assert_eq!(server.read(&mut buffer).await, Ok(0));
        server.close().await;
    })
    .await;
}
