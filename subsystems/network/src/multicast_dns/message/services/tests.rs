use core::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use alloc::{vec, vec::Vec};

use super::super::read;
use super::*;

const HTTP: Announcement = Announcement {
    service_type: "_http._tcp",
    port: 80,
    text: &["path=/", "floor=two"],
};
static LIST: [Announcement; 2] = [
    HTTP,
    Announcement {
        service_type: "_xila._udp",
        port: 4242,
        text: &[],
    },
];
const TYPE: &str = "_http._tcp.local";
const INSTANCE: &str = "host._http._tcp.local";
const ALL_TYPES: &str = "_services._dns-sd._udp.local";

fn services() -> Services {
    Services::new(&LIST).unwrap()
}

fn addresses() -> Addresses {
    let mut addresses = Addresses::new();
    addresses.push(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)));
    addresses.push(IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 7)));
    addresses
}

fn encode(name: &str) -> Vec<u8> {
    let label = |label: &str| [[label.len() as u8].as_slice(), label.as_bytes()].concat();
    let mut bytes: Vec<u8> = name.split('.').flat_map(label).collect();
    bytes.push(0);
    bytes
}

/// A query with the identifier 0x1234 for names and types.
fn query(questions: &[(&str, u16)]) -> Vec<u8> {
    let mut packet = vec![0x12, 0x34, 0, 0, 0, questions.len() as u8, 0, 0, 0, 0, 0, 0];
    for (name, question_type) in questions {
        packet.extend(encode(name));
        packet.extend([0, *question_type as u8, 0, 1]);
    }
    packet
}

/// `packet` with a record, counted at the position `count` of the header.
fn with_record(
    mut packet: Vec<u8>,
    count: usize,
    (name, record_type, time_to_live): (&str, u16, u8),
    data: &[u8],
) -> Vec<u8> {
    packet[count] += 1;
    packet.extend(encode(name));
    packet.extend([0, record_type as u8, 0, 1, 0, 0, 0, time_to_live]);
    packet.extend([0, data.len() as u8]);
    packet.extend(data);
    packet
}

/// Read a message as the responder of `host` does.
fn event(packet: &[u8], probing: bool) -> Event {
    let host = Name::new("host");
    let event = read(packet, &host, &addresses(), probing);
    let services_event = services().read(packet, &host, probing, event);
    services_event.unwrap_or(event)
}

fn answer(packet: &[u8], legacy: bool) -> Vec<u8> {
    let Event::Question(question) = event(packet, false) else {
        panic!("not a question");
    };
    let mut buffer = vec![0; services().message_size(4)];
    let host = Name::new("host");
    let length = services().write_answer(&mut buffer, &host, &addresses(), &question, legacy);
    buffer.truncate(length.unwrap());
    buffer
}

#[test]
fn a_question_for_a_type_gets_all_records_of_its_service() {
    let expected = [
        b"\0\0\x84\0\0\0\0\x03\0\0\0\x02".as_slice(),
        b"\x05_http\x04_tcp\x05local\0\0\x0c\0\x01\0\0\0\x78\0\x07\x04host\xc0\x0c",
        b"\xc0\x28\0\x21\x80\x01\0\0\0\x78\0\x12\0\0\0\0\0\x50\x04host\x05local\0",
        b"\xc0\x28\0\x10\x80\x01\0\0\0\x78\0\x11\x06path=/\x09floor=two",
        b"\xc0\x41\0\x01\x80\x01\0\0\0\x78\0\x04\xc0\0\x02\x07",
        b"\xc0\x41\0\x1c\x80\x01\0\0\0\x78\0\x10\xfe\x80\0\0\0\0\0\0\0\0\0\0\0\0\0\x07",
    ];
    let packet = query(&[("_HTTP._tcp.local", TYPE_POINTER)]);
    assert_eq!(answer(&packet, false), expected.concat());
}

#[test]
fn a_legacy_question_for_all_types_gets_a_list_with_a_short_time_to_live() {
    let expected = [
        b"\x12\x34\x84\0\0\x01\0\x02\0\0\0\0".as_slice(),
        b"\x09_services\x07_dns-sd\x04_udp\x05local\0\0\x0c\0\x01",
        b"\x09_services\x07_dns-sd\x04_udp\x05local\0\0\x0c\0\x01",
        b"\0\0\0\x0a\0\x12\x05_http\x04_tcp\x05local\0",
        b"\xc0\x2e\0\x0c\0\x01\0\0\0\x0a\0\x12\x05_xila\x04_udp\x05local\0",
    ];
    let packet = query(&[(ALL_TYPES, TYPE_POINTER)]);
    assert_eq!(answer(&packet, true), expected.concat());
    // The addresses are two more answers if the message asks for the host too.
    let packet = query(&[(ALL_TYPES, TYPE_POINTER), ("host.local", TYPE_ANY)]);
    assert_eq!(answer(&packet, false)[4..12], [0, 0, 0, 4, 0, 0, 0, 0]);
}

#[test]
fn other_and_damaged_questions_are_ignored() {
    for question in [
        ("_other._tcp.local", TYPE_POINTER),
        ("_http._tcp", TYPE_POINTER),
        (TYPE, TYPE_SERVICE),
        ("other._http._tcp.local", TYPE_SERVICE),
        (INSTANCE, 1),
    ] {
        let event = event(&query(&[question]), false);
        assert_eq!(event, Event::Ignore, "{question:?}");
    }
    let packet = query(&[(TYPE, TYPE_POINTER)]);
    for length in 0..packet.len() {
        assert_eq!(event(&packet[..length], false), Event::Ignore);
    }
    // A response, another class and a name that points to itself.
    for (position, bytes) in [(2, [0x84, 0]), (packet.len() - 2, [0, 3]), (12, [0xC0, 12])] {
        let mut packet = packet.clone();
        packet[position..position + 2].copy_from_slice(&bytes);
        assert_eq!(event(&packet, false), Event::Ignore, "{position}");
    }
}

#[test]
fn a_service_answer_says_that_the_host_has_no_ipv6_address() {
    let mut addresses = Addresses::new();
    addresses.push(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)));
    let host = Name::new("host");
    let packet = query(&[(TYPE, TYPE_POINTER), ("host.local", 28)]);
    let event = read(&packet, &host, &addresses, false);
    let Some(Event::Question(question)) = services().read(&packet, &host, false, event) else {
        panic!("not a question");
    };
    let mut buffer = vec![0; services().message_size(4)];
    let length = services().write_answer(&mut buffer, &host, &addresses, &question, false);
    // PTR, SRV, TXT, A and NSEC.
    assert_eq!(buffer[4..12], [0, 0, 0, 5, 0, 0, 0, 0]);
    let answer = &buffer[..length.unwrap()];
    // The record ends the message: its bit map has the type A only.
    assert!(answer.windows(4).any(|window| window == [0, 47, 0x80, 1]));
    assert!(answer.ends_with(&[0, 1, 0x40]));
}

#[test]
fn a_known_instance_is_not_sent_again() {
    for (time_to_live, instance, is_known) in [
        (60, INSTANCE, true),
        (59, INSTANCE, false),
        (120, "other._http._tcp.local", false),
    ] {
        let record = (TYPE, TYPE_POINTER, time_to_live);
        let packet = with_record(query(&[(TYPE, TYPE_POINTER)]), 7, record, &encode(instance));
        let is_ignored = event(&packet, false) == Event::Ignore;
        assert_eq!(is_ignored, is_known, "{instance} {time_to_live}");
    }
}

#[test]
fn another_service_with_the_name_is_a_conflict() {
    for (port, host, time_to_live, is_conflict) in [
        (80, "HOST.local", 120, false),
        (81, "host.local", 120, true),
        (80, "other.local", 120, true),
        (81, "host.local", 0, false),
    ] {
        let record = (INSTANCE, TYPE_SERVICE, time_to_live);
        let data = [[0, 0, 0, 0, 0, port].as_slice(), &encode(host)].concat();
        let mut response = with_record(query(&[]), 7, record, &data);
        response[2] = 0x84;
        assert_eq!(event(&response, false) == Event::Conflict, is_conflict);

        let probe = with_record(query(&[(INSTANCE, TYPE_ANY)]), 9, record, &data);
        assert_eq!(event(&probe, true) == Event::Conflict, is_conflict);
        // The owner of the name answers the probe and keeps the name.
        assert_ne!(event(&probe, false), Event::Conflict);
        assert_eq!(answer(&probe, false)[7], 3);
    }
}

#[test]
fn the_largest_messages_fit_and_are_no_conflict_for_their_sender() {
    let label = "a".repeat(MAXIMUM_HOST_NAME_LENGTH);
    let host = Name::new(&label);
    let mut addresses = Addresses::new();
    for index in 1..=MAXIMUM_ADDRESSES as u16 {
        addresses.push(IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, index)));
    }
    let mut buffer = vec![0; services().message_size(label.len())];
    let length = services().write_probe(&mut buffer, &host, &addresses);
    let probe = buffer[..length.unwrap()].to_vec();
    let length = services().write_announcement(&mut buffer, &host, &addresses);
    let announcement = buffer[..length.unwrap()].to_vec();
    let read = |packet: &[u8], probing| {
        let event = read(packet, &host, &addresses, probing);
        let services_event = services().read(packet, &host, probing, event);
        services_event.unwrap_or(event)
    };
    assert_eq!(read(&announcement, true), Event::Ignore);
    let Event::Question(question) = read(&probe, true) else {
        panic!("not a question");
    };
    assert!(question.probe && question.unicast);

    let instance = [label.as_str(), TYPE].join(".");
    let packet = query(&[
        (&instance, TYPE_ANY),
        (ALL_TYPES, TYPE_ANY),
        ("_xila._udp.local", TYPE_ANY),
    ]);
    let Event::Question(question) = read(&packet, false) else {
        panic!("not a question");
    };
    let length = services().write_answer(&mut buffer, &host, &addresses, &question, true);
    assert!(length.is_some());
    let addresses = MAXIMUM_ADDRESSES as u8;
    assert_eq!(buffer[4..12], [0, 1, 0, 8, 0, 0, 0, addresses]);
}

#[test]
fn invalid_services_are_refused() {
    let is_valid = |list: &[Announcement]| Services::new(list.to_vec().leak()).is_some();
    assert!(is_valid(&[HTTP]) && is_valid(&[]));
    let with_type = |service_type| Announcement {
        service_type,
        ..HTTP
    };
    let types = ["http._tcp", "_http", "_http._sctp", "_._tcp"];
    for service_type in types.into_iter().chain(["_sixteen-letters1._tcp"]) {
        assert!(!is_valid(&[with_type(service_type)]), "{service_type}");
    }
    let longest: &'static str = "a".repeat(255).leak();
    let too_long: &'static [&'static str] = vec![longest; 5].leak();
    for text in [too_long, &[""]] {
        assert!(!is_valid(&[Announcement { text, ..HTTP }]));
    }
    assert!(!is_valid(&[Announcement { port: 0, ..HTTP }]));
    assert!(!is_valid(&[HTTP, with_type("_HTTP._tcp")]));
}
