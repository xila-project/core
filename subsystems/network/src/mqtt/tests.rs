//! Tests of the MQTT client device against a scripted broker on the loopback interface.
//!
//! The broker side uses byte strings that follow the MQTT specifications (3.1.1 and 5.0),
//! not the encoder of the client crate.

extern crate std;

use alloc::vec::Vec;
use core::{
    future::{Future, poll_fn, ready},
    time::Duration,
};

use embassy_futures::select::{Either, select};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use file_system::{BaseOperations, CharacterDevice, Context, ReadyEvents};
use io_error::Kind;
use minimq::{Buffers, ConfigBuilder, Protocol, Session};
use testing_support::logger::warning_count;
use zeroize::Zeroizing;

use super::{
    frame::{self, Command},
    session::{self, Shared, serve},
    *,
};
use crate::{
    Port, TcpSocket,
    stream::Stream,
    tests::{initialize, task_manager, wait_ready},
};

const HOST: [u8; 4] = [127, 0, 0, 1];

/// Fail a test that waits too long.
async fn within<T>(future: impl Future<Output = T>) -> T {
    match select(future, task::sleep(Duration::from_secs(20))).await {
        Either::First(value) => value,
        Either::Second(_) => panic!("the test timed out"),
    }
}

fn build(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::from([kind]);
    frame.extend_from_slice(&u16::try_from(body.len()).unwrap().to_le_bytes());
    frame.extend_from_slice(body);
    frame
}

fn short(bytes: &[u8]) -> Vec<u8> {
    let mut field = Vec::from([u8::try_from(bytes.len()).unwrap()]);
    field.extend_from_slice(bytes);
    field
}

#[expect(clippy::too_many_arguments, reason = "one argument for each field")]
fn connect_frame(
    abi: u16,
    protocol: u8,
    flags: u8,
    keep_alive: u16,
    port: u16,
    reserved: u16,
    identifier: &str,
    user: &str,
    password: &str,
) -> Vec<u8> {
    let mut body = Vec::from(abi.to_le_bytes());
    body.extend_from_slice(&[protocol, flags]);
    body.extend_from_slice(&keep_alive.to_le_bytes());
    body.extend_from_slice(&port.to_le_bytes());
    body.extend_from_slice(&reserved.to_le_bytes());
    body.extend(short(b"127.0.0.1"));
    body.extend(short(identifier.as_bytes()));
    body.extend(short(user.as_bytes()));
    body.extend(short(password.as_bytes()));
    build(0x01, &body)
}

fn connect(protocol: u8, flags: u8, keep_alive: u16, port: u16, identifier: &str) -> Vec<u8> {
    connect_frame(1, protocol, flags, keep_alive, port, 0, identifier, "", "")
}

fn subscribe(quality: u8, filter: &str) -> Vec<u8> {
    let mut body = Vec::from([0, 0, quality]);
    body.extend_from_slice(filter.as_bytes());
    build(0x02, &body)
}

fn unsubscribe(filter: &str) -> Vec<u8> {
    build(0x03, &[&[0, 0], filter.as_bytes()].concat())
}

fn publish(flags: u8, topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::from([0, 0, flags]);
    body.extend_from_slice(&u16::try_from(topic.len()).unwrap().to_le_bytes());
    body.extend_from_slice(topic.as_bytes());
    body.extend_from_slice(payload);
    build(0x04, &body)
}

/// `command`, with an identifier: the device returns its result.
fn identified(identifier: u16, mut command: Vec<u8>) -> Vec<u8> {
    command[3..5].copy_from_slice(&identifier.to_le_bytes());
    command
}

fn open(device: &MqttClientDevice) -> Context {
    let mut context = Context::new_empty();
    device.open(&mut context).unwrap();
    context
}

async fn write(
    device: &MqttClientDevice,
    context: &mut Context,
    bytes: &[u8],
) -> io_error::Result<usize> {
    poll_fn(|cx| device.write(context, cx, bytes, 0)).await
}

async fn read(
    device: &MqttClientDevice,
    context: &mut Context,
    buffer: &mut [u8],
) -> io_error::Result<usize> {
    poll_fn(|cx| device.read(context, cx, buffer, 0)).await
}

/// Read one whole event frame, `chunk` bytes at a time.
async fn event(device: &MqttClientDevice, context: &mut Context, chunk: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut total = None;
    while total.is_none_or(|total| bytes.len() < total) {
        let mut buffer = std::vec![0; chunk];
        let length = read(device, context, &mut buffer).await.unwrap();
        assert_ne!(length, 0, "the stream ended inside an event");
        bytes.extend_from_slice(&buffer[..length]);
        if total.is_none() && bytes.len() >= 3 {
            total = Some(3 + usize::from(u16::from_le_bytes([bytes[1], bytes[2]])));
        }
    }
    assert_eq!(Some(bytes.len()), total, "a read crossed an event boundary");
    bytes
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

async fn read_exact(socket: &mut TcpSocket, buffer: &mut [u8]) {
    let mut filled = 0;
    while filled < buffer.len() {
        let length = socket.read(&mut buffer[filled..]).await.unwrap();
        assert_ne!(length, 0, "the client closed the connection");
        filled += length;
    }
}

/// Read one MQTT control packet, including its fixed header.
async fn packet(socket: &mut TcpSocket) -> Vec<u8> {
    let mut packet = std::vec![0; 1];
    read_exact(socket, &mut packet).await;
    let mut length = 0;
    let mut shift = 0;
    loop {
        let mut byte = [0];
        read_exact(socket, &mut byte).await;
        packet.push(byte[0]);
        length |= usize::from(byte[0] & 0x7f) << shift;
        shift += 7;
        if byte[0] & 0x80 == 0 {
            break;
        }
    }
    let start = packet.len();
    packet.resize(start + length, 0);
    read_exact(socket, &mut packet[start..]).await;
    packet
}

async fn send(socket: &mut TcpSocket, bytes: &[u8]) {
    let mut sent = 0;
    while sent < bytes.len() {
        sent += socket.write(&bytes[sent..]).await.unwrap();
    }
}

#[test]
fn commands_are_parsed() {
    let connect = connect(4, 0b11, 30, 1883, "id");
    let Command::Connect(connect) = Command::parse(&connect).unwrap() else {
        panic!("not a connect command");
    };
    assert_eq!(
        (connect.version, connect.keep_alive, connect.port),
        (4, 30, 1883)
    );
    assert!(connect.clean_session && connect.tls);
    assert_eq!(
        (connect.host, connect.client_identifier, connect.user_name),
        ("127.0.0.1", "id", "")
    );

    let publish = identified(0x0102, publish(0b101, "a/b", b"xy"));
    assert!(matches!(
        Command::parse(&publish).unwrap(),
        Command::Publish {
            identifier: 0x0102,
            quality: 1,
            retain: true,
            topic: "a/b",
            payload: b"xy"
        }
    ));
    assert!(matches!(
        Command::parse(&subscribe(2, "a/#")).unwrap(),
        Command::Subscribe {
            identifier: 0,
            quality: 2,
            filter: "a/#"
        }
    ));
    assert!(matches!(
        Command::parse(&identified(3, unsubscribe("a/#"))).unwrap(),
        Command::Unsubscribe {
            identifier: 3,
            filter: "a/#"
        }
    ));
    assert!(matches!(
        Command::parse(&build(0x05, b"")).unwrap(),
        Command::Disconnect
    ));
}

#[test]
fn malformed_commands_are_rejected() {
    let bad: [Vec<u8>; 19] = [
        Vec::new(),
        std::vec![0x05, 0],
        // The body is longer than the length field.
        std::vec![0x05, 0, 0, 0],
        // Unknown kind.
        build(0x7f, b""),
        // A disconnect with a body.
        build(0x05, b"x"),
        subscribe(3, "a"),
        subscribe(1, ""),
        unsubscribe(""),
        // The body ends inside the identifier.
        build(0x03, b"a"),
        publish(0b11, "a", b""),
        publish(0b1000, "a", b""),
        publish(0, "", b""),
        // The topic is longer than the body.
        build(0x04, &[0, 0, 0, 9, 0, b'a']),
        connect(3, 0, 0, 1883, "id"),
        connect(4, 0b100_0000, 0, 1883, "id"),
        // A version of the frame layouts that this device does not know.
        connect_frame(2, 4, 0, 0, 1883, 0, "id", "", ""),
        // A reserved field that is not zero.
        connect_frame(1, 4, 0, 0, 1883, 1, "id", "", ""),
        // MQTT 3.1.1 allows a password only with a user name.
        connect_frame(1, 4, 0, 0, 1883, 0, "id", "", "secret"),
        // The body ends inside the fixed fields.
        build(0x01, &[1, 0, 4, 0]),
    ];
    for bytes in bad {
        assert_eq!(
            Command::parse(&bytes).err(),
            Some(Kind::InvalidArgument),
            "{bytes:?}"
        );
    }
    assert_eq!(
        Command::parse(&connect(4, 0, 0, 0, "id")).err(),
        Some(Kind::InvalidArgument)
    );
    let credentials = connect_frame(1, 5, 0, 0, 1883, 0, "id", "user", "secret");
    let Command::Connect(credentials) = Command::parse(&credentials).unwrap() else {
        panic!("not a connect command");
    };
    assert_eq!(
        (
            credentials.version,
            credentials.user_name,
            credentials.password
        ),
        (5, "user", &b"secret"[..])
    );
}

#[test]
fn events_use_the_documented_layout() {
    assert_eq!(frame::connected(true).unwrap(), [0x81, 1, 0, 1]);
    assert_eq!(
        frame::message(1, true, "a/b", b"hi").unwrap(),
        [0x82, 8, 0, 0b101, 3, 0, b'a', b'/', b'b', b'h', b'i']
    );
    assert_eq!(frame::completed(0x0102).unwrap(), [0x84, 2, 0, 2, 1]);
    assert_eq!(frame::disconnected(None), [0x83, 2, 0, 0, 0]);
    let kind = Kind::TimedOut.id().to_le_bytes();
    assert_eq!(
        frame::disconnected(Some(Kind::TimedOut)),
        [0x83, 2, 0, kind[0], kind[1]]
    );
}

#[task::test]
async fn an_mqtt_3_1_1_session_publishes_and_receives() {
    within(async {
        const PORT: u16 = 51201;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;

        let command = connect(4, 0b1, 0, PORT, "xila");
        assert_eq!(
            write(&device, &mut context, &command).await,
            Ok(command.len())
        );
        accept(&mut listener, PORT).await;
        assert_eq!(
            packet(&mut listener).await,
            [
                0x10, 0x10, 0, 4, b'M', b'Q', b'T', b'T', 4, 0x02, 0, 0, 0, 4, b'x', b'i', b'l',
                b'a'
            ]
        );
        send(&mut listener, &[0x20, 0x02, 0x00, 0x00]).await;
        assert_eq!(event(&device, &mut context, 64).await, [0x81, 1, 0, 0]);

        write(&device, &mut context, &subscribe(1, "a/b"))
            .await
            .unwrap();
        let packet_subscribe = packet(&mut listener).await;
        assert_eq!(packet_subscribe[..2], [0x82, 8]);
        assert_eq!(packet_subscribe[4..], [0, 3, b'a', b'/', b'b', 1]);
        send(
            &mut listener,
            &[0x90, 3, packet_subscribe[2], packet_subscribe[3], 1],
        )
        .await;

        send(
            &mut listener,
            &[0x30, 7, 0, 3, b'a', b'/', b'b', b'h', b'i'],
        )
        .await;
        assert_eq!(
            event(&device, &mut context, 64).await,
            [0x82, 8, 0, 0, 3, 0, b'a', b'/', b'b', b'h', b'i']
        );

        write(&device, &mut context, &publish(0b100, "c/d", b"yo"))
            .await
            .unwrap();
        assert_eq!(
            packet(&mut listener).await,
            [0x31, 7, 0, 3, b'c', b'/', b'd', b'y', b'o']
        );

        write(&device, &mut context, &publish(0b1, "e", b"z"))
            .await
            .unwrap();
        let packet_publish = packet(&mut listener).await;
        assert_eq!(packet_publish[..2], [0x32, 6]);
        assert_eq!(packet_publish[2..5], [0, 1, b'e']);
        assert_eq!(packet_publish[7], b'z');
        send(
            &mut listener,
            &[0x40, 2, packet_publish[5], packet_publish[6]],
        )
        .await;

        write(&device, &mut context, &unsubscribe("a/b"))
            .await
            .unwrap();
        let packet_unsubscribe = packet(&mut listener).await;
        assert_eq!(packet_unsubscribe[0], 0xa2);
        assert_eq!(packet_unsubscribe[4..], [0, 3, b'a', b'/', b'b']);
        send(
            &mut listener,
            &[0xb0, 2, packet_unsubscribe[2], packet_unsubscribe[3]],
        )
        .await;

        write(&device, &mut context, &build(0x05, b""))
            .await
            .unwrap();
        assert_eq!(packet(&mut listener).await, [0xe0, 0]);
        assert_eq!(event(&device, &mut context, 64).await, [0x83, 2, 0, 0, 0]);
        assert_eq!(read(&device, &mut context, &mut [0; 8]).await, Ok(0));
        let command = publish(0, "a", b"");
        assert_eq!(
            write(&device, &mut context, &command).await,
            Err(Kind::BrokenPipe)
        );
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn closing_the_device_disconnects_from_the_broker() {
    within(async {
        const PORT: u16 = 51206;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;

        write(&device, &mut context, &connect(4, 1, 0, PORT, "x"))
            .await
            .unwrap();
        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        send(&mut listener, &[0x20, 2, 0, 0]).await;
        event(&device, &mut context, 64).await;
        device.close(&mut context).unwrap();
        assert_eq!(packet(&mut listener).await, [0xe0, 0]);
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn a_refused_connection_ends_the_session_with_an_error() {
    within(async {
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);

        // No listener on this port.
        write(&device, &mut context, &connect(4, 1, 0, 51299, "x"))
            .await
            .unwrap();
        let ended = event(&device, &mut context, 64).await;
        assert_eq!(ended[..3], [0x83, 2, 0]);
        assert_ne!(u16::from_le_bytes([ended[3], ended[4]]), 0);
        assert_eq!(read(&device, &mut context, &mut [0; 8]).await, Ok(0));
        assert_eq!(
            write(&device, &mut context, &build(0x05, b"")).await,
            Err(Kind::BrokenPipe)
        );
        device.close(&mut context).unwrap();
    })
    .await;
}

#[task::test]
async fn a_rejected_connection_ends_the_session_with_a_protocol_error() {
    within(async {
        const PORT: u16 = 51207;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;

        write(&device, &mut context, &connect(4, 1, 0, PORT, "x"))
            .await
            .unwrap();
        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        // Return code 5: not authorized.
        send(&mut listener, &[0x20, 2, 0, 5]).await;
        let kind = Kind::ProtocolError.id().to_le_bytes();
        assert_eq!(
            event(&device, &mut context, 64).await,
            [0x83, 2, 0, kind[0], kind[1]]
        );
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn an_mqtt_5_session_connects_subscribes_and_receives() {
    within(async {
        const PORT: u16 = 51202;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;

        write(&device, &mut context, &connect(5, 0, 0, PORT, "xila"))
            .await
            .unwrap();
        accept(&mut listener, PORT).await;
        let packet_connect = packet(&mut listener).await;
        assert_eq!(packet_connect[0], 0x10);
        assert_eq!(packet_connect[2..9], [0, 4, b'M', b'Q', b'T', b'T', 5]);
        send(&mut listener, &[0x20, 3, 0, 0, 0]).await;
        assert_eq!(event(&device, &mut context, 64).await, [0x81, 1, 0, 0]);

        write(&device, &mut context, &subscribe(0, "t"))
            .await
            .unwrap();
        let packet_subscribe = packet(&mut listener).await;
        assert_eq!(packet_subscribe[0], 0x82);
        send(
            &mut listener,
            &[0x90, 4, packet_subscribe[2], packet_subscribe[3], 0, 0],
        )
        .await;

        // Topic, empty properties, payload.
        send(&mut listener, &[0x30, 7, 0, 1, b't', 0, b'o', b'k', b'!']).await;
        assert_eq!(
            event(&device, &mut context, 64).await,
            [0x82, 7, 0, 0, 1, 0, b't', b'o', b'k', b'!']
        );

        write(&device, &mut context, &build(0x05, b""))
            .await
            .unwrap();
        assert_eq!(packet(&mut listener).await[0], 0xe0);
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn an_event_can_be_read_one_byte_at_a_time() {
    within(async {
        const PORT: u16 = 51203;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;

        write(&device, &mut context, &connect(4, 1, 0, PORT, "x"))
            .await
            .unwrap();
        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        send(&mut listener, &[0x20, 2, 0, 0]).await;
        assert_eq!(event(&device, &mut context, 1).await, [0x81, 1, 0, 0]);
        write(&device, &mut context, &subscribe(0, "q"))
            .await
            .unwrap();
        let subscription = packet(&mut listener).await;
        send(
            &mut listener,
            &[0x90, 3, subscription[2], subscription[3], 0],
        )
        .await;
        send(&mut listener, &[0x30, 4, 0, 1, b'q', b'!']).await;
        assert_eq!(
            event(&device, &mut context, 1).await,
            [0x82, 5, 0, 0, 1, 0, b'q', b'!']
        );
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn many_acknowledged_publications_do_not_stall() {
    within(async {
        const PORT: u16 = 51204;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;

        write(&device, &mut context, &connect(4, 1, 0, PORT, "x"))
            .await
            .unwrap();
        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        send(&mut listener, &[0x20, 2, 0, 0]).await;
        event(&device, &mut context, 64).await;

        let writer = async {
            for number in 0..12u8 {
                write(&device, &mut context, &publish(0b1, "n", &[number]))
                    .await
                    .unwrap();
            }
        };
        let broker = async {
            for number in 0..12u8 {
                let received = packet(&mut listener).await;
                assert_eq!(received[0], 0x32);
                assert_eq!(received[received.len() - 1], number);
                send(&mut listener, &[0x40, 2, received[5], received[6]]).await;
            }
        };
        embassy_futures::join::join(writer, broker).await;
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn the_session_sends_keep_alive_packets() {
    within(async {
        const PORT: u16 = 51205;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;

        write(&device, &mut context, &connect(4, 1, 2, PORT, "x"))
            .await
            .unwrap();
        accept(&mut listener, PORT).await;
        let packet_connect = packet(&mut listener).await;
        // The keep-alive interval is in the variable header.
        assert_eq!(packet_connect[10..12], [0, 2]);
        send(&mut listener, &[0x20, 2, 0, 0]).await;
        event(&device, &mut context, 64).await;
        assert_eq!(packet(&mut listener).await, [0xc0, 0]);
        send(&mut listener, &[0xd0, 0]).await;
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn a_session_ends_when_the_network_is_lost() {
    within(async {
        let (manager, lost) = crate::tests::initialize_lossy().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let reset = Kind::ConnectionReset.id().to_le_bytes();

        for (port, publishes) in [(51240, true), (51241, false)] {
            let mut context = open(&device);
            let mut listener = manager.new_tcp_socket(1024, 1024, None).await.unwrap();
            listener
                .with_mutable(|socket| socket.listen(port).unwrap())
                .await;
            // A keep-alive of 2 seconds gives the socket a limit of 3 seconds.
            write(&device, &mut context, &connect(4, 1, 2, port, "x"))
                .await
                .unwrap();
            accept(&mut listener, port).await;
            packet(&mut listener).await;
            send(&mut listener, &[0x20, 2, 0, 0]).await;
            event(&device, &mut context, 64).await;

            if publishes {
                // The broker sends no MQTT packet for longer than the limit. Its TCP
                // stack answers the probes, so the session stays open.
                task::sleep(Duration::from_secs(5)).await;
                assert_eq!(packet(&mut listener).await, [0xc0, 0]);
                write(&device, &mut context, &publish(0, "d", b"1"))
                    .await
                    .unwrap();
                assert_eq!(packet(&mut listener).await, [0x30, 4, 0, 1, b'd', b'1']);
            }

            lost.store(true, core::sync::atomic::Ordering::Relaxed);
            if publishes {
                // More often than the keep-alive time, so the client sends no ping.
                while write(&device, &mut context, &publish(0, "d", b"1"))
                    .await
                    .is_ok()
                {
                    task::sleep(Duration::from_millis(500)).await;
                }
            }
            assert_eq!(
                event(&device, &mut context, 64).await,
                [0x83, 2, 0, reset[0], reset[1]]
            );
            device.close(&mut context).unwrap();
            listener.close_forced().await;
            lost.store(false, core::sync::atomic::Ordering::Relaxed);
        }
    })
    .await;
}

#[task::test]
async fn a_tls_request_without_the_service_fails() {
    within(async {
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);

        write(&device, &mut context, &connect(4, 0b11, 0, 8883, "x"))
            .await
            .unwrap();
        let kind = Kind::Unsupported.id().to_le_bytes();
        assert_eq!(
            event(&device, &mut context, 64).await,
            [0x83, 2, 0, kind[0], kind[1]]
        );
        device.close(&mut context).unwrap();
    })
    .await;
}

#[task::test]
async fn commands_are_checked_when_they_are_written() {
    within(async {
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);

        assert_eq!(
            read(&device, &mut context, &mut [0; 8]).await,
            Err(Kind::NotConnected)
        );
        assert_eq!(
            write(&device, &mut context, &subscribe(0, "a")).await,
            Err(Kind::NotConnected)
        );
        assert_eq!(
            write(&device, &mut context, b"\x01").await,
            Err(Kind::InvalidArgument)
        );
        assert_eq!(
            write(&device, &mut context, &publish(0, "a", &[0; 2000])).await,
            Err(Kind::MessageTooLarge)
        );

        // A second `CONNECT` fails while the first session runs.
        let command = connect(4, 0, 0, 51298, "x");
        write(&device, &mut context, &command).await.unwrap();
        assert_eq!(
            write(&device, &mut context, &command).await,
            Err(Kind::InvalidState)
        );
        device.close(&mut context).unwrap();
    })
    .await;
}

#[task::test]
async fn a_duplicated_opening_keeps_the_session_until_the_last_close() {
    within(async {
        const PORT: u16 = 51208;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;

        write(&device, &mut context, &connect(4, 1, 0, PORT, "x"))
            .await
            .unwrap();
        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        send(&mut listener, &[0x20, 2, 0, 0]).await;

        let mut duplicate = device.clone_context(&context).unwrap();
        device.close(&mut context).unwrap();
        assert_eq!(event(&device, &mut duplicate, 64).await, [0x81, 1, 0, 0]);
        write(&device, &mut duplicate, &publish(0, "d", b"1"))
            .await
            .unwrap();
        assert_eq!(packet(&mut listener).await, [0x30, 4, 0, 1, b'd', b'1']);
        device.close(&mut duplicate).unwrap();
        assert_eq!(packet(&mut listener).await, [0xe0, 0]);
        listener.close_forced().await;
    })
    .await;
}

/// Open a session with a broker that accepts it.
async fn session(
    device: &MqttClientDevice,
    context: &mut Context,
    protocol: u8,
    port: u16,
) -> TcpSocket {
    let mut listener = listen(port).await;
    let command = connect(protocol, 1, 0, port, "x");
    write(device, context, &command).await.unwrap();
    accept(&mut listener, port).await;
    packet(&mut listener).await;
    // The answer of MQTT 5 has an empty list of properties.
    let accepted: &[u8] = if protocol == 5 {
        &[0x20, 3, 0, 0, 0]
    } else {
        &[0x20, 2, 0, 0]
    };
    send(&mut listener, accepted).await;
    assert_eq!(event(device, context, 64).await[0], 0x81);
    listener
}

/// Probe one time.
fn probe(device: &MqttClientDevice, context: &Context, interests: ReadyEvents) -> ReadyEvents {
    device.readiness(context, interests).unwrap().unwrap()
}

#[task::test]
async fn each_session_has_its_own_readiness() {
    within(async {
        const PORT: u16 = 51255;
        const BOTH: ReadyEvents = ReadyEvents::READ.union(ReadyEvents::WRITE);
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut first = open(&device);
        let mut second = open(&device);
        assert_eq!(probe(&device, &first, BOTH), BOTH);
        let mut first_broker = session(&device, &mut first, 4, PORT).await;

        // A command waits in the queue until the broker accepts the second session.
        let mut second_broker = listen(PORT + 1).await;
        write(&device, &mut second, &connect(4, 1, 0, PORT + 1, "y"))
            .await
            .unwrap();
        write(&device, &mut second, &publish(0, "d", b"1"))
            .await
            .unwrap();
        assert_eq!(probe(&device, &second, BOTH), ReadyEvents::empty());
        let (events, ()) =
            embassy_futures::join::join(wait_ready(&device, &second, ReadyEvents::WRITE), async {
                accept(&mut second_broker, PORT + 1).await;
                packet(&mut second_broker).await;
                send(&mut second_broker, &[0x20, 2, 0, 0]).await;
            })
            .await;
        assert_eq!(events, ReadyEvents::WRITE);
        assert_eq!(event(&device, &mut second, 64).await[0], 0x81);

        // A message for one session ends the wait for this session only.
        assert_eq!(probe(&device, &first, BOTH), ReadyEvents::WRITE);
        let (events, ()) =
            embassy_futures::join::join(wait_ready(&device, &first, ReadyEvents::READ), async {
                task::sleep(Duration::from_millis(50)).await;
                send(&mut first_broker, &[0x30, 4, 0, 1, b'd', b'1']).await;
            })
            .await;
        assert_eq!(events, ReadyEvents::READ);
        assert_eq!(
            probe(&device, &second, ReadyEvents::READ),
            ReadyEvents::empty()
        );
        // The rest of an event that the application read in part is ready.
        let mut byte = [0];
        assert_eq!(read(&device, &mut first, &mut byte).await, Ok(1));
        assert_eq!(probe(&device, &first, ReadyEvents::READ), ReadyEvents::READ);
        while probe(&device, &first, ReadyEvents::READ) == ReadyEvents::READ {
            read(&device, &mut first, &mut byte).await.unwrap();
        }

        // The end of the session.
        let (events, ()) =
            embassy_futures::join::join(wait_ready(&device, &second, ReadyEvents::READ), async {
                task::sleep(Duration::from_millis(50)).await;
                second_broker.close_forced().await;
            })
            .await;
        assert_eq!(events, ReadyEvents::READ | ReadyEvents::HANGUP);
        assert_eq!(event(&device, &mut second, 64).await[0], 0x83);
        assert_eq!(read(&device, &mut second, &mut [0; 8]).await, Ok(0));
        assert_eq!(
            probe(&device, &first, ReadyEvents::READ),
            ReadyEvents::empty()
        );
        device.close(&mut first).unwrap();
        device.close(&mut second).unwrap();
        first_broker.close_forced().await;
    })
    .await;
}

/// The session can end while an event waits. The end then follows this event at once, without a
/// turn of the session task, because the probe reports it.
#[task::test]
async fn a_finished_session_never_keeps_a_ready_reader_waiting() {
    let manager = initialize().await;
    let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
    let mut context = open(&device);
    let shared = context
        .share()
        .take_shared_data_of_type::<super::session::Shared>()
        .unwrap();
    shared.with_state(|state| state.phase = super::session::Phase::Running);
    shared.events.try_send(std::vec![0x82, 1, 0, 0]).unwrap();
    // This frame is not `CONNECT`, so the session ends in its first turn.
    // Without encrypted connections, `Tls` is the unit type.
    #[allow(clippy::let_unit_value)]
    let tls: super::session::Tls = Default::default();
    let mut run = core::pin::pin!(super::session::run(
        manager,
        tls,
        &shared,
        Configuration::DEFAULT,
        zeroize::Zeroizing::new(std::vec![0x05, 0, 0]),
    ));
    poll_fn(|cx| {
        let _ = run.as_mut().poll(cx);
        core::task::Poll::Ready(())
    })
    .await;

    const END: ReadyEvents = ReadyEvents::READ.union(ReadyEvents::HANGUP);
    let mut buffer = [0; 8];
    for (length, kind) in [(4, 0x82), (5, 0x83), (0, 0), (0, 0)] {
        assert_eq!(probe(&device, &context, ReadyEvents::READ), END);
        buffer[0] = 0;
        let result =
            poll_fn(|cx| core::task::Poll::Ready(device.read(&mut context, cx, &mut buffer, 0)))
                .await;
        assert_eq!(result, core::task::Poll::Ready(Ok(length)));
        assert_eq!(buffer[0], kind);
    }
    device.close(&mut context).unwrap();
}

/// Check that the device has no event now.
async fn no_event(device: &MqttClientDevice, context: &mut Context) {
    let mut buffer = [0; 8];
    let waiting = select(
        read(device, context, &mut buffer),
        task::sleep(Duration::from_millis(300)),
    )
    .await;
    assert!(matches!(waiting, Either::Second(_)), "an early event");
}

#[task::test]
async fn a_command_with_an_identifier_has_a_result() {
    within(async {
        const PORT: u16 = 51214;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = session(&device, &mut context, 4, PORT).await;

        for (command, answer) in [(subscribe(1, "a"), 0x90), (unsubscribe("a"), 0xb0)] {
            let command = identified(7, command);
            write(&device, &mut context, &command).await.unwrap();
            let sent = packet(&mut listener).await;
            no_event(&device, &mut context).await;
            let code: &[u8] = if answer == 0x90 { &[1] } else { &[] };
            let header = [answer, 2 + code.len() as u8, sent[2], sent[3]];
            send(&mut listener, &[&header, code].concat()).await;
            assert_eq!(event(&device, &mut context, 64).await, [0x84, 2, 0, 7, 0]);
        }

        // The broker acknowledges the second publication first.
        let mut packets = Vec::new();
        for identifier in [8, 0x0109] {
            let command = identified(identifier, publish(0b1, "n", b"1"));
            write(&device, &mut context, &command).await.unwrap();
            packets.push(publish_identifier(&packet(&mut listener).await));
        }
        no_event(&device, &mut context).await;
        for (index, expected) in [(1, [9, 1]), (0, [8, 0])] {
            let [high, low] = packets[index];
            send(&mut listener, &[0x40, 2, high, low]).await;
            let completed = event(&device, &mut context, 64).await;
            assert_eq!(completed, [0x84, 2, 0, expected[0], expected[1]]);
        }

        // A QoS 2 publication is complete after the second answer of the broker.
        let command = identified(10, publish(0b10, "n", b"1"));
        write(&device, &mut context, &command).await.unwrap();
        let [high, low] = publish_identifier(&packet(&mut listener).await);
        send(&mut listener, &[0x50, 2, high, low]).await;
        assert_eq!(packet(&mut listener).await, [0x62, 2, high, low]);
        no_event(&device, &mut context).await;
        send(&mut listener, &[0x70, 2, high, low]).await;
        assert_eq!(event(&device, &mut context, 64).await, [0x84, 2, 0, 10, 0]);

        // The broker does not acknowledge a QoS 0 publication.
        let command = identified(11, publish(0, "n", b"1"));
        write(&device, &mut context, &command).await.unwrap();
        assert_eq!(event(&device, &mut context, 64).await, [0x84, 2, 0, 11, 0]);

        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn a_ninth_publication_waits_for_the_first_result() {
    within(async {
        const PORT: u16 = 51215;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = session(&device, &mut context, 4, PORT).await;
        for identifier in 1..=9 {
            let command = identified(identifier, publish(0b1, "n", b"1"));
            write(&device, &mut context, &command).await.unwrap();
        }
        for identifier in 1..=9 {
            let [high, low] = publish_identifier(&packet(&mut listener).await);
            send(&mut listener, &[0x40, 2, high, low]).await;
            let completed = event(&device, &mut context, 64).await;
            assert_eq!(completed, [0x84, 2, 0, identifier, 0]);
        }
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn a_refused_publication_ends_the_session_without_its_result() {
    within(async {
        const PORT: u16 = 51216;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = session(&device, &mut context, 5, PORT).await;
        let command = identified(1, publish(0b1, "n", b"1"));
        write(&device, &mut context, &command).await.unwrap();
        let [high, low] = publish_identifier(&packet(&mut listener).await);
        // The reason code 0x87: not authorized.
        send(&mut listener, &[0x40, 3, high, low, 0x87]).await;
        let kind = Kind::ProtocolError.id().to_le_bytes();
        assert_eq!(
            event(&device, &mut context, 64).await,
            [0x83, 2, 0, kind[0], kind[1]]
        );
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn a_session_that_can_resume_refuses_quality_2_and_continues() {
    within(async {
        const PORT: u16 = 51217;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;
        // No clean session: the broker can resume an old one, but has none.
        let command = connect(4, 0, 0, PORT, "x");
        write(&device, &mut context, &command).await.unwrap();
        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        send(&mut listener, &[0x20, 2, 0, 0]).await;
        assert_eq!(event(&device, &mut context, 64).await, [0x81, 1, 0, 0]);

        let command = identified(2, publish(0b10, "n", b"1"));
        assert_eq!(
            write(&device, &mut context, &command).await,
            Err(Kind::Unsupported)
        );
        let command = identified(1, publish(0b1, "n", b"1"));
        write(&device, &mut context, &command).await.unwrap();
        let [high, low] = publish_identifier(&packet(&mut listener).await);
        send(&mut listener, &[0x40, 2, high, low]).await;
        assert_eq!(event(&device, &mut context, 64).await, [0x84, 2, 0, 1, 0]);
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

/// A connection that accepts a session and acknowledges one publication. The acknowledgement
/// arrives when the keep-alive packet is due. The flush of that packet does not end, until a
/// command interrupts it.
struct SlowConnection<'a> {
    incoming: &'static [u8],
    stalls: bool,
    stalled: &'a Signal<CriticalSectionRawMutex, ()>,
}

impl embedded_io::ErrorType for SlowConnection<'_> {
    type Error = Kind;
}

impl embedded_io_async::Read for SlowConnection<'_> {
    async fn read(&mut self, buffer: &mut [u8]) -> io_error::Result<usize> {
        const PACKET: usize = 4;
        if self.incoming.is_empty() {
            core::future::pending::<()>().await;
        }
        if self.incoming.len() == PACKET {
            // The client sends the keep-alive packet after half a second.
            std::thread::sleep(Duration::from_millis(600));
            self.stalls = true;
        }
        let rest = (self.incoming.len() - 1) % PACKET + 1;
        let length = buffer.len().min(rest);
        let (head, tail) = self.incoming.split_at(length);
        buffer[..length].copy_from_slice(head);
        self.incoming = tail;
        Ok(length)
    }
}

impl embedded_io_async::Write for SlowConnection<'_> {
    async fn write(&mut self, buffer: &[u8]) -> io_error::Result<usize> {
        Ok(buffer.len())
    }

    async fn flush(&mut self) -> io_error::Result<()> {
        if core::mem::take(&mut self.stalls) {
            self.stalled.signal(());
            core::future::pending::<()>().await;
        }
        Ok(())
    }
}

#[task::test]
async fn a_command_that_interrupts_the_session_does_not_delay_a_result() {
    let stalled = Signal::new();
    let (mut receive, mut transmit) = ([0; 128], [0; 128]);
    let configuration = ConfigBuilder::new(Buffers::new(&mut receive, &mut transmit))
        .client_id("x")
        .unwrap()
        .keepalive_interval(1)
        .protocol(Protocol::V3_1_1 {
            clean_session: true,
        });
    let mut session = Session::new(configuration);
    let connection = SlowConnection {
        incoming: &[0x20, 2, 0, 0, 0x40, 2, 0, 1],
        stalls: false,
        stalled: &stalled,
    };
    let mut connection = session.connect(connection).await.unwrap();

    let shared = Shared::new();
    let command = identified(7, publish(0b1, "n", b"1"));
    shared.commands.try_send(command).unwrap();
    let application = async {
        stalled.wait().await;
        shared.commands.send(publish(0, "n", b"2")).await;
        let limit = task::sleep(Duration::from_millis(200));
        select(shared.events.receive(), limit).await
    };
    let result = select(serve(&shared, &mut connection), application).await;
    let Either::Second(Either::First(event)) = result else {
        panic!("no result after the command");
    };
    assert_eq!(event, [0x84, 2, 0, 7, 0]);
}

/// The packet identifier of a QoS 1 `PUBLISH` packet whose topic is one byte long.
fn publish_identifier(packet: &[u8]) -> [u8; 2] {
    let mut offset = 1;
    while packet[offset] & 0x80 != 0 {
        offset += 1;
    }
    // After the length: the topic length (2 bytes), the topic (1 byte), the identifier.
    offset += 1 + 2 + 1;
    [packet[offset], packet[offset + 1]]
}

#[task::test]
async fn large_publications_wait_for_room_in_the_buffer() {
    within(async {
        const PORT: u16 = 51209;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;
        write(&device, &mut context, &connect(4, 1, 0, PORT, "x"))
            .await
            .unwrap();
        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        send(&mut listener, &[0x20, 2, 0, 0]).await;
        event(&device, &mut context, 64).await;

        // The second publication does not fit the buffer while the first waits for its
        // acknowledgement. The session waits and stays up.
        let payload = [7u8; 600];
        write(&device, &mut context, &publish(0b1, "n", &payload))
            .await
            .unwrap();
        write(&device, &mut context, &publish(0b1, "n", &payload))
            .await
            .unwrap();
        let first = packet(&mut listener).await;
        assert_eq!(first[0], 0x32);
        let pending = select(
            packet(&mut listener),
            task::sleep(Duration::from_millis(500)),
        )
        .await;
        assert!(
            matches!(pending, Either::Second(_)),
            "the second publication left before the first acknowledgement"
        );

        let identifier = publish_identifier(&first);
        send(&mut listener, &[0x40, 2, identifier[0], identifier[1]]).await;
        let second = packet(&mut listener).await;
        assert_eq!(second[0], 0x32);
        let identifier = publish_identifier(&second);
        send(&mut listener, &[0x40, 2, identifier[0], identifier[1]]).await;
        device.close(&mut context).unwrap();
        assert_eq!(packet(&mut listener).await, [0xe0, 0]);
        listener.close_forced().await;
    })
    .await;
}

/// Open a session with the default buffers. Write the largest command of each kind that waits for
/// an acknowledgement: the broker gets it, and the application gets its result. The same command
/// with one byte more fails, and the session continues. `size` is the largest frame.
async fn check_largest_commands(port: u16, connect: &[u8], accepted: &[u8], size: usize) {
    within(async {
        let version_5 = connect[5] == 5;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(port).await;
        write(&device, &mut context, connect).await.unwrap();
        accept(&mut listener, port).await;
        packet(&mut listener).await;
        send(&mut listener, accepted).await;
        assert_eq!(event(&device, &mut context, 64).await[0], 0x81);

        let text = |length| "f".repeat(length);
        let command = |kind, size: usize| match kind {
            0 => publish(1, "n", &std::vec![7; size - 9]),
            1 => subscribe(1, &text(size - 6)),
            _ => unsubscribe(&text(size - 5)),
        };
        for kind in 0..3 {
            let longer = command(kind, size + 1);
            assert_eq!(
                write(&device, &mut context, &longer).await,
                Err(Kind::MessageTooLarge),
                "command {kind}"
            );
            let largest = identified(7, command(kind, size));
            assert_eq!(largest.len(), size);
            write(&device, &mut context, &largest).await.unwrap();
            let sent = packet(&mut listener).await;
            let content = &largest[largest.len() - 600..];
            // The options of a subscription are the last byte.
            let end = sent.len() - usize::from(kind == 1);
            assert_eq!(&sent[end - 600..end], content);
            // The length of these packets has two bytes.
            let [high, low] = if kind == 0 {
                publish_identifier(&sent)
            } else {
                [sent[3], sent[4]]
            };
            let answer: &[u8] = match (kind, version_5) {
                (0, _) => &[0x40, 2, high, low],
                (1, false) => &[0x90, 3, high, low, 1],
                (1, true) => &[0x90, 4, high, low, 0, 1],
                (_, false) => &[0xb0, 2, high, low],
                (_, true) => &[0xb0, 4, high, low, 0, 0],
            };
            send(&mut listener, answer).await;
            assert_eq!(event(&device, &mut context, 64).await, [0x84, 2, 0, 7, 0]);
        }
        // A session with a will sends the packet only after this command.
        let disconnect = build(0x05, b"");
        write(&device, &mut context, &disconnect).await.unwrap();
        assert_eq!(packet(&mut listener).await[0], 0xe0);
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

const ACCEPTED: &[u8] = &[0x20, 2, 0, 0];
const ACCEPTED_5: &[u8] = &[0x20, 3, 0, 0, 0];

#[task::test]
async fn write_refuses_a_command_that_does_not_fit() {
    let connect = |protocol, port| connect(protocol, 1, 0, port, "x");
    check_largest_commands(51240, &connect(4, 51240), ACCEPTED, 979).await;
    check_largest_commands(51241, &connect(5, 51241), ACCEPTED_5, 979).await;
}

#[task::test]
async fn long_credentials_leave_less_room_for_a_command() {
    let (identifier, secret) = ("i".repeat(64), "s".repeat(128));
    let connect =
        |protocol, port| connect_frame(1, protocol, 1, 0, port, 0, &identifier, &secret, &secret);
    check_largest_commands(51242, &connect(4, 51242), ACCEPTED, 660).await;
    check_largest_commands(51243, &connect(5, 51243), ACCEPTED_5, 660).await;
}

#[task::test]
async fn an_assigned_identifier_leaves_less_room_for_a_command() {
    // The property 0x12 is the client identifier that the broker assigned, with the longest length.
    let accepted = [&[0x20, 70, 0, 0, 67, 0x12, 0, 64][..], &[b'i'; 64]].concat();
    let connect = connect(5, 1, 0, 51244, "");
    check_largest_commands(51244, &connect, &accepted, 916).await;
}

#[task::test]
async fn a_broker_without_quality_1_gets_the_largest_subscription() {
    within(async {
        const PORT: u16 = 51245;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;
        let command = connect(5, 1, 0, PORT, "x");
        write(&device, &mut context, &command).await.unwrap();
        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        // The property 0x24 is the largest QoS.
        send(&mut listener, &[0x20, 5, 0, 0, 2, 0x24, 0]).await;
        assert_eq!(event(&device, &mut context, 64).await[0], 0x81);
        let longer = subscribe(0, &"f".repeat(980 - 6));
        assert_eq!(
            write(&device, &mut context, &longer).await,
            Err(Kind::MessageTooLarge)
        );
        let largest = subscribe(0, &"f".repeat(979 - 6));
        write(&device, &mut context, &largest).await.unwrap();
        assert_eq!(packet(&mut listener).await[0], 0x82);
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn a_connect_packet_that_does_not_fit_ends_the_session() {
    within(async {
        const PORT: u16 = 51246;
        let manager = initialize().await;
        let command = connect_frame(1, 5, 1, 0, PORT, 0, "x", "user", &"s".repeat(6));
        // The frame has the smallest permitted buffer. The packet needs one byte more.
        let configuration = Configuration {
            transmit_buffer_size: command.len() as u16 + 8,
            ..Configuration::DEFAULT
        };
        let device = MqttClientDevice::new(manager, task_manager(), configuration);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;
        write(&device, &mut context, &command).await.unwrap();
        accept(&mut listener, PORT).await;
        let kind = Kind::MessageTooLarge.id().to_le_bytes();
        assert_eq!(
            event(&device, &mut context, 64).await,
            [0x83, 2, 0, kind[0], kind[1]]
        );
        device.close(&mut context).unwrap();
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn a_subscription_waits_while_eight_publications_wait_for_acknowledgements() {
    within(async {
        const PORT: u16 = 51210;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;
        write(&device, &mut context, &connect(4, 1, 0, PORT, "x"))
            .await
            .unwrap();
        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        send(&mut listener, &[0x20, 2, 0, 0]).await;
        event(&device, &mut context, 64).await;

        // The client keeps at most eight packets that wait for an acknowledgement.
        for number in 0..8u8 {
            write(&device, &mut context, &publish(0b1, "n", &[number]))
                .await
                .unwrap();
        }
        write(&device, &mut context, &subscribe(0, "a"))
            .await
            .unwrap();
        let mut identifiers = Vec::new();
        for _ in 0..8 {
            identifiers.push(publish_identifier(&packet(&mut listener).await));
        }
        let pending = select(
            packet(&mut listener),
            task::sleep(Duration::from_millis(500)),
        )
        .await;
        assert!(
            matches!(pending, Either::Second(_)),
            "the subscription left while eight packets waited"
        );

        for identifier in identifiers {
            send(&mut listener, &[0x40, 2, identifier[0], identifier[1]]).await;
        }
        let subscription = packet(&mut listener).await;
        assert_eq!(subscription[0], 0x82);
        send(
            &mut listener,
            &[0x90, 3, subscription[2], subscription[3], 0],
        )
        .await;
        device.close(&mut context).unwrap();
        assert_eq!(packet(&mut listener).await, [0xe0, 0]);
        listener.close_forced().await;
    })
    .await;
}

#[task::test]
async fn commands_written_before_a_close_are_sent() {
    within(async {
        const PORT: u16 = 51211;
        let manager = initialize().await;
        let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
        let mut context = open(&device);
        let mut listener = listen(PORT).await;
        write(&device, &mut context, &connect(4, 1, 0, PORT, "x"))
            .await
            .unwrap();
        write(&device, &mut context, &publish(0, "t", b"hello"))
            .await
            .unwrap();
        // The session is still connecting.
        device.close(&mut context).unwrap();

        accept(&mut listener, PORT).await;
        packet(&mut listener).await;
        send(&mut listener, &[0x20, 2, 0, 0]).await;
        assert_eq!(
            packet(&mut listener).await,
            [0x30, 8, 0, 1, b't', b'h', b'e', b'l', b'l', b'o']
        );
        assert_eq!(packet(&mut listener).await, [0xe0, 0]);
        listener.close_forced().await;
    })
    .await;
}

/// A `CONNECT` frame with the retained will `s` = `off` at QoS 1.
fn connect_with_will(port: u16) -> Vec<u8> {
    add_will(connect(4, 0b1_1101, 0, port, "x"))
}

fn add_will(mut frame: Vec<u8>) -> Vec<u8> {
    frame.extend(short(b"s"));
    frame.extend(short(b"off"));
    frame[1] = u8::try_from(frame.len() - 3).unwrap();
    frame
}

#[cfg(feature = "mqtt_last_will")]
#[task::test]
async fn a_will_leaves_less_room_for_a_command() {
    check_largest_commands(51247, &connect_with_will(51247), ACCEPTED, 975).await;
    // Here the limit is only one byte below that of the client library. Thus the test fails when
    // a new version of the library adds a property to the packet.
    let connect = connect_frame(1, 5, 0b1_1101, 0, 51248, 0, "x", "user", &"s".repeat(6));
    check_largest_commands(51248, &add_will(connect), ACCEPTED_5, 965).await;
}

#[cfg(not(feature = "mqtt_last_will"))]
#[test]
fn a_will_needs_the_feature() {
    assert!(matches!(
        Command::parse(&connect_with_will(1883)),
        Err(Kind::Unsupported)
    ));
}

/// The application closes the device. With `disconnect`, it writes `DISCONNECT` first.
#[cfg(feature = "mqtt_last_will")]
async fn close_a_session_with_a_will(port: u16, disconnect: bool) {
    let manager = initialize().await;
    let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT);
    let mut context = open(&device);
    let mut listener = listen(port).await;

    write(&device, &mut context, &connect_with_will(port))
        .await
        .unwrap();
    accept(&mut listener, port).await;
    assert_eq!(
        packet(&mut listener).await,
        [
            0x10, 0x15, 0, 4, b'M', b'Q', b'T', b'T', 4, 0x2e, 0, 0, 0, 1, b'x', 0, 1, b's', 0, 3,
            b'o', b'f', b'f'
        ]
    );
    send(&mut listener, &[0x20, 2, 0, 0]).await;
    event(&device, &mut context, 64).await;
    if disconnect {
        write(&device, &mut context, &build(0x05, b""))
            .await
            .unwrap();
    }
    device.close(&mut context).unwrap();
    if disconnect {
        assert_eq!(packet(&mut listener).await, [0xe0, 0]);
    }
    // The connection ends, and without `DISCONNECT` the broker publishes the will.
    assert_eq!(listener.read(&mut [0; 8]).await.unwrap(), 0);
    listener.close_forced().await;
}

#[cfg(feature = "mqtt_last_will")]
#[task::test]
async fn closing_the_device_keeps_the_will() {
    within(close_a_session_with_a_will(51212, false)).await;
}

#[cfg(feature = "mqtt_last_will")]
#[task::test]
async fn a_disconnect_command_discards_the_will() {
    within(close_a_session_with_a_will(51213, true)).await;
}

#[cfg(feature = "mqtt_last_will")]
#[test]
fn malformed_wills_are_rejected() {
    let will = |flags, topic: &[u8], rest: &[u8]| {
        let mut frame = connect(4, flags, 0, 1883, "x");
        frame.extend(short(topic));
        frame.extend_from_slice(rest);
        frame[1] = u8::try_from(frame.len() - 3).unwrap();
        frame
    };
    assert!(Command::parse(&will(0b100, b"t", &[0])).is_ok());
    for bad in [
        // QoS 3, an empty topic, a wildcard, a long topic, no payload, a trailing byte and
        // a will flag without a will.
        will(0b11_0100, b"t", &[0]),
        will(0b100, b"", &[0]),
        will(0b100, b"a/#", &[0]),
        will(0b100, &[b't'; 129], &[0]),
        will(0b100, b"t", &[]),
        will(0b100, b"t", &[0, 0]),
        connect(4, 0b1000, 0, 1883, "x"),
    ] {
        assert!(matches!(Command::parse(&bad), Err(Kind::InvalidArgument)));
    }
}

#[cfg(feature = "transport_layer_security")]
const NO_TLS: session::Tls = None;
#[cfg(not(feature = "transport_layer_security"))]
const NO_TLS: session::Tls = ();

/// Read until the connection ends. A closed connection gives `Ok(0)`, and an aborted
/// connection gives an error.
async fn end_of(socket: &mut TcpSocket) -> io_error::Result<usize> {
    let mut bytes = [0; 64];
    loop {
        match socket.read(&mut bytes).await {
            Ok(count) if count > 0 => {}
            end => return end,
        }
    }
}

/// How the session of [`a_session_closes_or_aborts_its_connection`] ends.
enum End {
    Disconnect,
    /// The application closes the device while a publication waits for room.
    Interrupted,
    Refused,
    InvalidPacket,
}

#[task::test]
async fn a_session_closes_or_aborts_its_connection() {
    within(async {
        let manager = initialize().await;
        for (port, end) in [
            (51274, End::Disconnect),
            (51275, End::Refused),
            (51276, End::InvalidPacket),
            (51279, End::Interrupted),
        ] {
            let mut listener = listen(port).await;
            let shared = Shared::new();
            if matches!(end, End::Disconnect) {
                shared.commands.try_send(build(0x05, b"")).unwrap();
            }
            let warnings = warning_count();
            // The session runs on the thread of the test, which thus counts its warnings.
            let client = session::run(
                manager,
                NO_TLS,
                &shared,
                Configuration::DEFAULT,
                Zeroizing::new(connect(4, 1, 0, port, "x")),
            );
            let broker = async {
                accept(&mut listener, port).await;
                packet(&mut listener).await;
                match end {
                    End::Disconnect => {
                        send(&mut listener, &[0x20, 2, 0, 0]).await;
                        assert_eq!(packet(&mut listener).await, [0xe0, 0]);
                        assert_eq!(end_of(&mut listener).await, Ok(0));
                    }
                    End::Interrupted => {
                        send(&mut listener, &[0x20, 2, 0, 0]).await;
                        // The broker acknowledges none of the eight publications.
                        for _ in 0..8 {
                            shared.commands.send(publish(0b1, "n", b"1")).await;
                            packet(&mut listener).await;
                        }
                        shared.commands.send(publish(0b1, "n", b"1")).await;
                        shared.close();
                        assert_eq!(end_of(&mut listener).await, Ok(0));
                    }
                    End::Refused => {
                        send(&mut listener, &[0x20, 2, 0, 5]).await;
                        assert!(end_of(&mut listener).await.is_err());
                    }
                    End::InvalidPacket => {
                        send(&mut listener, &[0x20, 2, 0, 0, 0, 0]).await;
                        assert!(end_of(&mut listener).await.is_err());
                    }
                }
            };
            embassy_futures::join::join(client, broker).await;
            if matches!(end, End::Disconnect | End::Interrupted) {
                assert_eq!(warning_count(), warnings);
            }
            listener.close_forced().await;
        }
    })
    .await;
}

#[task::test]
async fn a_plain_stream_ends_in_time_and_without_a_warning() {
    within(async {
        let manager = initialize().await;
        let warnings = warning_count();

        // Nothing listens on this port.
        assert!(
            Stream::connect_tcp(manager, "127.0.0.1", 51277)
                .await
                .is_err()
        );
        // Drop the attempt while the connection opens. No interface has this address.
        let attempt = Stream::connect_tcp(manager, "192.0.2.1", 51277);
        assert!(matches!(
            select(attempt, ready(())).await,
            Either::Second(())
        ));

        // The peer reads nothing and its buffer is small, so the close cannot finish.
        const PORT: u16 = 51278;
        let mut listener = manager.new_tcp_socket(64, 64, None).await.unwrap();
        listener
            .with_mutable(|socket| socket.listen(PORT).unwrap())
            .await;
        let (stream, ()) = embassy_futures::join::join(
            Stream::connect_tcp(manager, "127.0.0.1", PORT),
            accept(&mut listener, PORT),
        )
        .await;
        let mut stream = stream.unwrap();
        embedded_io_async::Write::write_all(&mut stream, &[0; 512])
            .await
            .unwrap();
        stream
            .end(true, embassy_time::Duration::from_millis(200))
            .await;
        drop(stream);
        assert!(end_of(&mut listener).await.is_err());
        assert_eq!(warning_count(), warnings);
        listener.close_forced().await;
    })
    .await;
}

/// The stream aborts the socket only while the connection opens.
#[task::test]
async fn a_dropped_plain_stream_closes_with_a_warning() {
    within(async {
        const PORT: u16 = 51280;
        let manager = initialize().await;
        let mut listener = listen(PORT).await;
        let (stream, ()) = embassy_futures::join::join(
            Stream::connect_tcp(manager, "127.0.0.1", PORT),
            accept(&mut listener, PORT),
        )
        .await;
        let warnings = warning_count();
        drop(stream.unwrap());
        assert_eq!(warning_count(), warnings + 1);
        assert_eq!(end_of(&mut listener).await, Ok(0));
        listener.close_forced().await;
    })
    .await;
}

/// The scripted broker behind a TLS server.
#[cfg(all(
    feature = "transport_layer_security",
    not(any(target_os = "none", target_family = "wasm"))
))]
#[expect(clippy::disallowed_types, reason = "rustls takes an alloc::sync::Arc")]
mod tls {
    use std::io::{ErrorKind, Read as _, Write as _};

    use alloc::sync::Arc;
    use rustls::{ServerConfig, ServerConnection};

    use super::*;
    use crate::tls::tests::native::TrustedServer;

    struct Broker {
        socket: TcpSocket,
        server: ServerConnection,
        received: Vec<u8>,
    }

    impl Broker {
        fn new(socket: TcpSocket, configuration: Arc<ServerConfig>) -> Self {
            Self {
                socket,
                server: ServerConnection::new(configuration).unwrap(),
                received: Vec::new(),
            }
        }

        async fn flush(&mut self) {
            while self.server.wants_write() {
                let mut records = Vec::new();
                self.server.write_tls(&mut records).unwrap();
                send(&mut self.socket, &records).await;
            }
        }

        /// Read records until the client sent `length` bytes of plain text.
        async fn fill(&mut self, length: usize) {
            while self.received.len() < length {
                self.flush().await;
                let mut records = [0; 512];
                let count = self.socket.read(&mut records).await.unwrap();
                assert_ne!(count, 0, "the client closed the connection");
                let mut records = &records[..count];
                while !records.is_empty() {
                    self.server.read_tls(&mut records).unwrap();
                    self.server.process_new_packets().unwrap();
                    let mut plain = [0; 128];
                    loop {
                        match self.server.reader().read(&mut plain) {
                            Ok(0) => break,
                            Ok(count) => self.received.extend_from_slice(&plain[..count]),
                            Err(error) => {
                                assert_eq!(error.kind(), ErrorKind::WouldBlock);
                                break;
                            }
                        }
                    }
                }
            }
        }

        /// Read one MQTT control packet. Its remaining length is at most 127 bytes.
        async fn packet(&mut self) -> Vec<u8> {
            self.fill(2).await;
            let length = 2 + usize::from(self.received[1]);
            self.fill(length).await;
            self.received.drain(..length).collect()
        }

        async fn send(&mut self, bytes: &[u8]) {
            self.server.writer().write_all(bytes).unwrap();
            self.flush().await;
        }

        /// Read until the client closed. Return whether `close_notify` came first.
        async fn closed_with_close_notify(&mut self) -> bool {
            loop {
                let mut records = [0; 512];
                let count = self.socket.read(&mut records).await.unwrap();
                let mut records = &records[..count];
                while !records.is_empty() {
                    self.server.read_tls(&mut records).unwrap();
                    self.server.process_new_packets().unwrap();
                }
                if count == 0 {
                    return self.server.process_new_packets().unwrap().peer_has_closed();
                }
            }
        }
    }

    #[task::test]
    async fn a_session_over_tls_publishes_and_receives() {
        within(async {
            const PORT: u16 = 51230;
            let manager = initialize().await;
            let server = TrustedServer::install(manager).await;
            let device = MqttClientDevice::new(manager, task_manager(), Configuration::DEFAULT)
                .with_tls(server.service);
            let mut context = open(&device);
            let mut listener = listen(PORT).await;

            // A keep-alive time sets the limit on the socket under the TLS connection.
            let command = connect(4, 0b11, 60, PORT, "xila");
            assert_eq!(
                write(&device, &mut context, &command).await,
                Ok(command.len())
            );
            accept(&mut listener, PORT).await;
            let mut broker = Broker::new(listener, server.configuration.clone());
            assert_eq!(
                broker.packet().await,
                [
                    0x10, 0x10, 0, 4, b'M', b'Q', b'T', b'T', 4, 0x02, 0, 60, 0, 4, b'x', b'i',
                    b'l', b'a'
                ]
            );
            broker.send(&[0x20, 0x02, 0x00, 0x00]).await;
            assert_eq!(event(&device, &mut context, 64).await, [0x81, 1, 0, 0]);

            write(&device, &mut context, &publish(0b1, "e", b"z"))
                .await
                .unwrap();
            let publication = broker.packet().await;
            assert_eq!(publication[..5], [0x32, 6, 0, 1, b'e']);
            assert_eq!(publication[7], b'z');
            broker
                .send(&[0x40, 2, publication[5], publication[6]])
                .await;

            broker
                .send(&[0x30, 7, 0, 3, b'a', b'/', b'b', b'h', b'i'])
                .await;
            assert_eq!(
                event(&device, &mut context, 64).await,
                [0x82, 8, 0, 0, 3, 0, b'a', b'/', b'b', b'h', b'i']
            );

            write(&device, &mut context, &build(0x05, b""))
                .await
                .unwrap();
            assert_eq!(broker.packet().await, [0xe0, 0]);
            assert!(broker.closed_with_close_notify().await);
            assert_eq!(event(&device, &mut context, 64).await, [0x83, 2, 0, 0, 0]);
            device.close(&mut context).unwrap();
            broker.socket.close_forced().await;
            server.remove(manager).await;
        })
        .await;
    }
}
