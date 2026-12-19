//! Tests of the MQTT frame codec.
//!
//! The expected bytes follow the frame layout of the module `device::mqtt`.

use alloc::vec::Vec;

use io_error::Kind;

use super::frame::{self, Command};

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
    let mut body = Vec::from([quality]);
    body.extend_from_slice(filter.as_bytes());
    build(0x02, &body)
}

fn publish(flags: u8, topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::from([flags]);
    body.extend_from_slice(&u16::try_from(topic.len()).unwrap().to_le_bytes());
    body.extend_from_slice(topic.as_bytes());
    body.extend_from_slice(payload);
    build(0x04, &body)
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

    let publish = publish(0b101, "a/b", b"xy");
    assert!(matches!(
        Command::parse(&publish).unwrap(),
        Command::Publish {
            quality: 1,
            retain: true,
            topic: "a/b",
            payload: b"xy"
        }
    ));
    assert!(matches!(
        Command::parse(&subscribe(2, "a/#")).unwrap(),
        Command::Subscribe {
            quality: 2,
            filter: "a/#"
        }
    ));
    assert!(matches!(
        Command::parse(&build(0x03, b"a/#")).unwrap(),
        Command::Unsubscribe { filter: "a/#" }
    ));
    assert!(matches!(
        Command::parse(&build(0x05, b"")).unwrap(),
        Command::Disconnect
    ));
}

#[test]
fn malformed_commands_are_rejected() {
    let bad: [Vec<u8>; 18] = [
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
        build(0x03, b""),
        publish(0b11, "a", b""),
        publish(0b1000, "a", b""),
        publish(0, "", b""),
        // The topic is longer than the body.
        build(0x04, &[0, 9, 0, b'a']),
        connect(3, 0, 0, 1883, "id"),
        connect(4, 0b100, 0, 1883, "id"),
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
    assert_eq!(frame::disconnected(None).unwrap(), [0x83, 2, 0, 0, 0]);
    let kind = Kind::TimedOut.id().to_le_bytes();
    assert_eq!(
        frame::disconnected(Some(Kind::TimedOut)).unwrap(),
        [0x83, 2, 0, kind[0], kind[1]]
    );
}
