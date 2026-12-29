use alloc::{vec, vec::Vec};
use core::net::Ipv6Addr;

use super::*;

const BOTH: DnsQueryKind = DnsQueryKind::A.union(DnsQueryKind::Aaaa);
const IDENTIFIER: u16 = 0x1234;

/// The name, type, time to live and data of a record.
type RecordFields<'a> = (&'a str, u16, u32, &'a [u8]);

fn response(identifier: u16, records: &[RecordFields<'_>]) -> Vec<u8> {
    let mut buffer = [0; 1024];
    let mut writer = Writer::new(&mut buffer);
    writer.header(identifier, 0x8400, [0, records.len() as u16, 0, 0]);
    for (name, record_type, time_to_live, data) in records {
        writer.name(&Name::new(name));
        writer.u16(*record_type);
        writer.u16(CLASS_INTERNET | TOP_BIT);
        writer.bytes(&time_to_live.to_be_bytes());
        writer.u16(data.len() as u16);
        writer.bytes(data);
    }
    let length = writer.finish().unwrap();
    buffer[..length].to_vec()
}

#[test]
fn an_invalid_name_or_query_type_sends_nothing() {
    let error = |name: &str, kind| Query::new(name, kind, 0).err();
    for name in ["", "a..b", "a.", &"a".repeat(64)] {
        assert_eq!(error(name, BOTH), Some(ResolveError::InvalidName), "{name}");
    }
    let long = [&*"a".repeat(63); 4].join(".");
    assert_eq!(error(&long, BOTH), Some(ResolveError::NameTooLong));
    assert_eq!(
        error("host", DnsQueryKind::Ns),
        Some(ResolveError::UnsupportedQuery)
    );
}

#[test]
fn a_query_asks_for_the_requested_types_in_one_message() {
    let both = b"\0\x02\0\0\0\0\0\0\x04host\x05local\0\0\x01\0\x01\xc0\x0c\0\x1c\0\x01";
    let ipv6 = b"\0\x01\0\0\0\0\0\0\x04host\x05local\0\0\x1c\0\x01";
    for (kind, expected) in [(BOTH, both.as_slice()), (DnsQueryKind::Aaaa, ipv6)] {
        let query = Query::new("host", kind, IDENTIFIER).unwrap();
        let mut buffer = vec![0; query.size];
        query.write(&mut buffer);
        assert_eq!(buffer, [b"\x12\x34\0\0".as_slice(), expected].concat());
    }
}

#[test]
fn an_answer_has_a_limited_number_of_addresses_and_ipv4_first() {
    let query = Query::new("host", BOTH, IDENTIFIER).unwrap();
    let ipv4: Vec<[u8; 4]> = (1..=6).map(|last| [192, 0, 2, last]).collect();
    let ipv6 = Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 7).octets();
    let mut records: Vec<RecordFields<'_>> = vec![
        ("HOST", TYPE_AAAA, 120, &ipv6),
        ("host", TYPE_AAAA, 120, &ipv6),
    ];
    records.extend(ipv4.iter().map(|data| ("host", TYPE_A, 10, &data[..])));
    let mut expected: Vec<IpAddr> = ipv4[..4].iter().copied().map(IpAddr::from).collect();
    expected.push(ipv6.into());
    assert_eq!(query.read(&response(IDENTIFIER, &records)), Some(expected));
}

#[test]
fn a_message_without_a_usable_answer_is_ignored() {
    let query = Query::new("host", DnsQueryKind::A, IDENTIFIER).unwrap();
    let address: &[u8] = &[192, 0, 2, 7];
    let good = response(IDENTIFIER, &[("host", TYPE_A, 120, address)]);
    assert!(query.read(&good).is_some());

    for length in 0..good.len() {
        assert_eq!(query.read(&good[..length]), None, "{length} bytes");
    }
    let refused: [(&str, RecordFields<'_>); 10] = [
        ("another name", ("other", TYPE_A, 120, address)),
        ("a longer name", ("a.host", TYPE_A, 120, address)),
        ("another type", ("host", TYPE_AAAA, 120, &[0x20; 16])),
        ("an alias", ("host", 5, 120, address)),
        ("a withdrawn record", ("host", TYPE_A, 0, address)),
        ("a wrong length", ("host", TYPE_A, 120, &address[..3])),
        ("no address", ("host", TYPE_A, 120, &[0, 0, 0, 0])),
        ("this host", ("host", TYPE_A, 120, &[127, 0, 0, 1])),
        ("a group", ("host", TYPE_A, 120, &[224, 0, 0, 251])),
        ("all hosts", ("host", TYPE_A, 120, &[255; 4])),
    ];
    for (name, record) in refused {
        assert_eq!(query.read(&response(IDENTIFIER, &[record])), None, "{name}");
    }
    for (name, position, value) in [
        ("another identifier", 0, 0xFF),
        ("a query", 2, 0x04),
        ("another operation", 2, 0x8C),
        ("an error", 3, 0x03),
        ("more records than data", 7, 2),
        ("a name that points to itself", 12, 0xC0),
    ] {
        let mut packet = good.clone();
        packet[position] = value;
        if value == 0xC0 {
            packet[position + 1] = position as u8;
        }
        assert_eq!(query.read(&packet), None, "{name}");
    }
}
