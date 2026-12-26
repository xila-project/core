//! The multicast DNS messages of a host name responder (RFC 6762).
//!
//! This module reads the questions and records of a received message that
//! concern one host name, and writes probes, announcements and answers for
//! that name. It handles the address records A and AAAA only. All functions
//! work on caller-provided buffers and allocate nothing.
//!
//! The reader accepts untrusted network data. It never indexes a buffer
//! without a check, follows at most [`MAXIMUM_POINTER_JUMPS`] name
//! compression pointers and accepts a pointer only when it goes backward to a
//! position after the header.

use core::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use smoltcp::wire::IpCidr;

#[cfg(feature = "multicast_dns_lookup")]
pub(crate) mod query;

/// The longest label of a host name: the DNS limit.
pub(crate) const MAXIMUM_HOST_NAME_LENGTH: usize = 63;

#[cfg(feature = "multicast_dns_services")]
pub(crate) mod services;

/// The size of a message header.
const HEADER_SIZE: usize = 12;

/// The record type of an IPv4 address.
const TYPE_A: u16 = 1;
/// The record type of an IPv6 address.
const TYPE_AAAA: u16 = 28;
/// The record type that lists the types of a name (RFC 6762 section 6.1).
const TYPE_NSEC: u16 = 47;
/// The question type that matches every record type.
const TYPE_ANY: u16 = 255;
/// The class Internet. In a question, the top bit asks for a unicast answer.
/// In a record, the top bit means "replace what you cached".
const CLASS_INTERNET: u16 = 1;
const CLASS_ANY: u16 = 255;
const TOP_BIT: u16 = 0x8000;

/// The flags of a response that comes from the owner of the records.
const FLAGS_RESPONSE: u16 = 0x8400;

/// The name compression pointers that the reader follows for one name.
const MAXIMUM_POINTER_JUMPS: usize = 8;

/// The time to live of the records that the responder sends, in seconds
/// (RFC 6762 section 10: 120 seconds for records with a host name).
pub(crate) const TIME_TO_LIVE: u32 = 120;

/// The largest time to live in an answer to a legacy unicast query
/// (RFC 6762 section 6.7).
const LEGACY_TIME_TO_LIVE: u32 = 10;

/// The last label of every name.
const TOP_LABEL: &[u8] = b"local";

/// The largest message that [`write_probe`], [`write_announcement`] and
/// [`write_answer`] produce, and so the size of the buffer that they need: a
/// header, the name (at most 64 bytes of host label and 7 bytes of `.local`),
/// a question, and per address a record of 16 (IPv4) or 28 (IPv6) bytes with
/// the name as a pointer.
pub(crate) const MAXIMUM_MESSAGE_SIZE: usize = HEADER_SIZE
    + 1
    + MAXIMUM_HOST_NAME_LENGTH
    + 1
    + TOP_LABEL.len()
    + 1
    + 4
    + MAXIMUM_ADDRESSES * (2 + 10 + 16);

/// The largest number of addresses that the responder advertises.
pub(crate) const MAXIMUM_ADDRESSES: usize = smoltcp::config::IFACE_MAX_ADDR_COUNT;

/// The addresses of the interface that the responder advertises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Addresses {
    entries: [Option<IpAddr>; MAXIMUM_ADDRESSES],
}

impl Addresses {
    pub(crate) const fn new() -> Self {
        Self {
            entries: [None; MAXIMUM_ADDRESSES],
        }
    }

    /// Add an address. An unspecified or multicast address is not advertised,
    /// a duplicate is skipped and an address past the capacity is dropped.
    pub(crate) fn push(&mut self, address: IpAddr) {
        if address.is_unspecified() || address.is_multicast() {
            return;
        }
        if self.entries.contains(&Some(address)) {
            return;
        }
        if let Some(slot) = self.entries.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(address);
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = IpAddr> + '_ {
        self.entries.iter().flatten().copied()
    }

    pub(crate) fn contains(&self, address: IpAddr) -> bool {
        self.entries.contains(&Some(address))
    }

    pub(crate) fn first_ipv4(&self) -> Option<Ipv4Addr> {
        self.iter().find_map(|address| match address {
            IpAddr::V4(address) => Some(address),
            IpAddr::V6(_) => None,
        })
    }

    pub(crate) fn first_ipv6(&self) -> Option<Ipv6Addr> {
        self.iter().find_map(|address| match address {
            IpAddr::V6(address) => Some(address),
            IpAddr::V4(_) => None,
        })
    }
}

impl From<&[IpCidr]> for Addresses {
    fn from(subnets: &[IpCidr]) -> Self {
        let mut addresses = Self::new();
        for subnet in subnets {
            addresses.push(subnet.address().into());
        }
        addresses
    }
}

/// What the reader found in a received message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// The message does not concern the host name, or it is malformed.
    Ignore,
    /// Another host claims the name with different addresses.
    Conflict,
    /// A host asks for the address records of the name.
    Question(Question),
}

/// A question about the host name, with what the answer needs to know.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Question {
    /// The message identifier. An answer to a multicast query uses zero.
    pub identifier: u16,
    /// The question asks for IPv4 addresses.
    pub wants_ipv4: bool,
    /// The question asks for IPv6 addresses.
    pub wants_ipv6: bool,
    /// The querier asked for a unicast answer (the top bit of the class).
    pub unicast: bool,
    /// The authority section proposes a record that answers the question.
    pub probe: bool,
    /// The type of the first question about the name, repeated in the question
    /// section of an answer to a legacy query.
    pub first_type: u16,
    /// The querier already knows all IPv4 addresses with a long enough time to
    /// live (RFC 6762 section 7.1).
    pub known_ipv4: bool,
    /// Same as `known_ipv4` for IPv6.
    pub known_ipv6: bool,
    /// The questions about the services of this board.
    #[cfg(feature = "multicast_dns_services")]
    pub services: services::Question,
}

/// A name under `local`. The host name has one label before `local`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Name<'a> {
    host: &'a [u8],
    /// The service type between the host label and `local`, or nothing.
    #[cfg(feature = "multicast_dns_services")]
    service: &'a [u8],
}

impl<'a> Name<'a> {
    /// The name `<host>.local`.
    pub(crate) fn new(host: &'a str) -> Self {
        Self {
            host: host.as_bytes(),
            #[cfg(feature = "multicast_dns_services")]
            service: &[],
        }
    }

    fn labels(&self) -> impl Iterator<Item = &'a [u8]> {
        let labels = self.host.split(|byte| *byte == b'.');
        #[cfg(feature = "multicast_dns_services")]
        let labels = labels.chain(
            self.service
                .split(|byte| *byte == b'.')
                .filter(|label| !label.is_empty()),
        );
        labels.chain(core::iter::once(TOP_LABEL))
    }

    /// Whether the name that starts at `start` in `packet` is this name,
    /// compared without regard to case, and the position after the name in the
    /// message. `None` when the name is malformed.
    fn read(&self, packet: &[u8], start: usize) -> Option<(bool, usize)> {
        let mut position = start;
        let mut end = None;
        let mut jumps = 0;
        let mut expected = self.labels();
        let mut matches = true;
        loop {
            // Do not follow a different name to its end. Many questions can point to one long name.
            if let (false, Some(end)) = (matches, end) {
                return Some((false, end));
            }
            let length = *packet.get(position)?;
            match length & 0xC0 {
                0x00 => {
                    if length == 0 {
                        matches &= expected.next().is_none();
                        return Some((matches, end.unwrap_or(position + 1)));
                    }
                    let label = packet.get(position + 1..position + 1 + usize::from(length))?;
                    matches &= expected
                        .next()
                        .is_some_and(|expected| label.eq_ignore_ascii_case(expected));
                    position += 1 + usize::from(length);
                }
                0xC0 => {
                    let low = *packet.get(position + 1)?;
                    let target = usize::from(length & 0x3F) << 8 | usize::from(low);
                    if end.is_none() {
                        end = Some(position + 2);
                    }
                    // Only a backward pointer after the header is valid. This
                    // also rules out a loop, and the count bounds the work.
                    if target < HEADER_SIZE || target >= position {
                        return None;
                    }
                    jumps += 1;
                    if jumps > MAXIMUM_POINTER_JUMPS {
                        return None;
                    }
                    position = target;
                }
                _ => return None,
            }
        }
    }
}

fn read_u16(packet: &[u8], position: usize) -> Option<u16> {
    let bytes = packet.get(position..position + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn read_u32(packet: &[u8], position: usize) -> Option<u32> {
    let bytes = packet.get(position..position + 4)?;
    Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// A record, as far as the responder needs it.
struct Record<'a> {
    matches_name: bool,
    record_type: u16,
    class: u16,
    time_to_live: u32,
    data: &'a [u8],
    end: usize,
}

fn read_record<'a>(packet: &'a [u8], name: &Name<'_>, start: usize) -> Option<Record<'a>> {
    let (matches_name, position) = name.read(packet, start)?;
    let record_type = read_u16(packet, position)?;
    let class = read_u16(packet, position + 2)?;
    let time_to_live = read_u32(packet, position + 4)?;
    let length = usize::from(read_u16(packet, position + 8)?);
    let data = packet.get(position + 10..position + 10 + length)?;
    Some(Record {
        matches_name,
        record_type,
        class,
        time_to_live,
        data,
        end: position + 10 + length,
    })
}

/// The address in the data of an A or AAAA record, if it has the right size.
fn record_address(record_type: u16, data: &[u8]) -> Option<IpAddr> {
    match (record_type, data.len()) {
        (TYPE_A, 4) => Some(IpAddr::V4(Ipv4Addr::new(
            data[0], data[1], data[2], data[3],
        ))),
        (TYPE_AAAA, 16) => {
            let mut octets = [0u8; 16];
            octets.copy_from_slice(data);
            Some(IpAddr::V6(Ipv6Addr::from(octets)))
        }
        _ => None,
    }
}

/// Read a received message. `addresses` are the addresses that the responder
/// advertises.
///
/// A response that claims the name with an address that is not in `addresses`
/// is a conflict. While `probing` is true, a probe of another host that
/// proposes other addresses for the name is a conflict too. This is simpler
/// than the tie-breaking of RFC 6762 section 8.2: both hosts of a simultaneous
/// probe choose a new name. A host that owns the name does not give it up for a
/// probe. It answers the probe, and the prober sees the conflict.
pub(crate) fn read(packet: &[u8], name: &Name<'_>, addresses: &Addresses, probing: bool) -> Event {
    read_inner(packet, name, addresses, probing).unwrap_or(Event::Ignore)
}

fn is_conflicting_record(record: &Record<'_>, addresses: &Addresses) -> bool {
    if !record.matches_name || record.class & !TOP_BIT != CLASS_INTERNET || record.time_to_live == 0
    {
        return false;
    }
    record_address(record.record_type, record.data)
        .is_some_and(|address| !addresses.contains(address))
}

fn read_inner(
    packet: &[u8],
    name: &Name<'_>,
    addresses: &Addresses,
    probing: bool,
) -> Option<Event> {
    if packet.len() < HEADER_SIZE {
        return None;
    }
    let identifier = read_u16(packet, 0)?;
    let flags = read_u16(packet, 2)?;
    let is_response = flags & 0x8000 != 0;
    let operation = (flags >> 11) & 0x0F;
    if operation != 0 || flags & 0x000F != 0 {
        return None;
    }
    let question_count = read_u16(packet, 4)?;
    let answer_count = read_u16(packet, 6)?;
    let authority_count = read_u16(packet, 8)?;
    let additional_count = read_u16(packet, 10)?;

    let mut position = HEADER_SIZE;
    let mut wants_ipv4 = false;
    let mut wants_ipv6 = false;
    let mut unicast = false;
    let mut first_type = None;
    for _ in 0..question_count {
        let (matches_name, after_name) = name.read(packet, position)?;
        let question_type = read_u16(packet, after_name)?;
        let class = read_u16(packet, after_name + 2)?;
        position = after_name + 4;
        if !matches_name || is_response || !matches!(class & !TOP_BIT, CLASS_INTERNET | CLASS_ANY) {
            continue;
        }
        let asks_ipv4 = matches!(question_type, TYPE_A | TYPE_ANY);
        let asks_ipv6 = matches!(question_type, TYPE_AAAA | TYPE_ANY);
        if !asks_ipv4 && !asks_ipv6 {
            continue;
        }
        wants_ipv4 |= asks_ipv4;
        wants_ipv6 |= asks_ipv6;
        unicast |= class & TOP_BIT != 0;
        first_type.get_or_insert(question_type);
    }

    // The answers of a query are the known answers. The answers of a response
    // are the claims on the name.
    let mut known = Addresses::new();
    for _ in 0..answer_count {
        let record = read_record(packet, name, position)?;
        position = record.end;
        if is_response {
            if is_conflicting_record(&record, addresses) {
                return Some(Event::Conflict);
            }
        } else if record.matches_name
            && record.class & !TOP_BIT == CLASS_INTERNET
            && record.time_to_live >= TIME_TO_LIVE / 2
            && let Some(address) = record_address(record.record_type, record.data)
        {
            known.push(address);
        }
    }

    let mut probe = false;
    for _ in 0..authority_count {
        let record = read_record(packet, name, position)?;
        position = record.end;
        if is_response {
            if is_conflicting_record(&record, addresses) {
                return Some(Event::Conflict);
            }
        } else if record.matches_name
            && record.class & !TOP_BIT == CLASS_INTERNET
            && ((wants_ipv4 && record.record_type == TYPE_A)
                || (wants_ipv6 && record.record_type == TYPE_AAAA))
            && let Some(address) = record_address(record.record_type, record.data)
        {
            probe = true;
            if probing && !addresses.contains(address) {
                return Some(Event::Conflict);
            }
        }
    }
    if is_response {
        for _ in 0..additional_count {
            let record = read_record(packet, name, position)?;
            position = record.end;
            if is_conflicting_record(&record, addresses) {
                return Some(Event::Conflict);
            }
        }
        return None;
    }

    let first_type = first_type?;
    let covers = |wanted: fn(&IpAddr) -> bool| {
        let mut any = false;
        for address in addresses.iter().filter(wanted) {
            any = true;
            if !known.contains(address) {
                return false;
            }
        }
        any
    };
    Some(Event::Question(Question {
        identifier,
        wants_ipv4,
        wants_ipv6,
        unicast,
        probe,
        first_type,
        known_ipv4: covers(IpAddr::is_ipv4),
        known_ipv6: covers(IpAddr::is_ipv6),
        #[cfg(feature = "multicast_dns_services")]
        services: services::Question::default(),
    }))
}

/// A writer over a caller buffer. It records an overflow instead of failing.
struct Writer<'a> {
    buffer: &'a mut [u8],
    length: usize,
    overflow: bool,
}

impl<'a> Writer<'a> {
    fn new(buffer: &'a mut [u8]) -> Self {
        Self {
            buffer,
            length: 0,
            overflow: false,
        }
    }

    fn bytes(&mut self, bytes: &[u8]) {
        match self.buffer.get_mut(self.length..self.length + bytes.len()) {
            Some(target) => {
                target.copy_from_slice(bytes);
                self.length += bytes.len();
            }
            None => self.overflow = true,
        }
    }

    fn u16(&mut self, value: u16) {
        self.bytes(&value.to_be_bytes());
    }

    fn header(&mut self, identifier: u16, flags: u16, counts: [u16; 4]) {
        self.u16(identifier);
        self.u16(flags);
        for count in counts {
            self.u16(count);
        }
    }

    fn name(&mut self, name: &Name<'_>) {
        // Each label has at most 63 bytes, checked when the name is chosen.
        for label in name.labels() {
            self.bytes(&[label.len() as u8]);
            self.bytes(label);
        }
        self.bytes(&[0]);
    }

    /// A record whose name is the pointer to the name at offset 12 of the
    /// message: the name of the first question or of the first record.
    fn address_record(&mut self, address: IpAddr, class: u16, time_to_live: u32) {
        self.bytes(&[0xC0, HEADER_SIZE as u8]);
        self.address_record_body(address, class, time_to_live);
    }

    /// The type, class, time to live and data of an address record.
    fn address_record_body(&mut self, address: IpAddr, class: u16, time_to_live: u32) {
        match address {
            IpAddr::V4(address) => self.record_body(TYPE_A, class, time_to_live, &address.octets()),
            IpAddr::V6(address) => {
                self.record_body(TYPE_AAAA, class, time_to_live, &address.octets());
            }
        }
    }

    fn record_body(&mut self, record_type: u16, class: u16, time_to_live: u32, data: &[u8]) {
        self.u16(record_type);
        self.u16(class);
        self.bytes(&time_to_live.to_be_bytes());
        self.u16(data.len() as u16);
        self.bytes(data);
    }

    /// The rest of an NSEC record after its name, which is at `name`: the name
    /// has A records and no other type. The next name of the record is the
    /// name itself, and the bit map of block 0 has the type 1.
    fn no_ipv6_record(&mut self, name: usize, class: u16, time_to_live: u32) {
        let [high, low] = (0xC000 | name as u16).to_be_bytes();
        self.record_body(TYPE_NSEC, class, time_to_live, &[high, low, 0, 1, 0x40]);
    }

    fn finish(self) -> Option<usize> {
        (!self.overflow).then_some(self.length)
    }
}

/// Write a probe (RFC 6762 section 8.1): a question of type ANY for the name,
/// with the proposed records in the authority section. Return the size of the
/// message, or `None` when the buffer is too small.
#[cfg_attr(feature = "multicast_dns_services", allow(dead_code))]
pub(crate) fn write_probe(
    buffer: &mut [u8],
    name: &Name<'_>,
    addresses: &Addresses,
) -> Option<usize> {
    let count = addresses.iter().count() as u16;
    let mut writer = Writer::new(buffer);
    writer.header(0, 0, [1, 0, count, 0]);
    writer.name(name);
    writer.u16(TYPE_ANY);
    // The first probe of a series asks for a unicast answer. Asking in every
    // probe is allowed and keeps the code small.
    writer.u16(CLASS_INTERNET | TOP_BIT);
    for address in addresses.iter() {
        writer.address_record(address, CLASS_INTERNET, TIME_TO_LIVE);
    }
    writer.finish()
}

/// Write an unsolicited answer with all addresses (RFC 6762 section 8.3). The
/// name is written once, in the first record, and the other records point to
/// it.
#[cfg_attr(feature = "multicast_dns_services", allow(dead_code))]
pub(crate) fn write_announcement(
    buffer: &mut [u8],
    name: &Name<'_>,
    addresses: &Addresses,
) -> Option<usize> {
    let count = addresses.iter().count() as u16;
    let mut writer = Writer::new(buffer);
    writer.header(0, FLAGS_RESPONSE, [0, count, 0, 0]);
    let mut first = true;
    for address in addresses.iter() {
        if first {
            writer.name(name);
            writer.address_record_body(address, CLASS_INTERNET | TOP_BIT, TIME_TO_LIVE);
            first = false;
        } else {
            writer.address_record(address, CLASS_INTERNET | TOP_BIT, TIME_TO_LIVE);
        }
    }
    writer.finish()
}

/// Whether the answer to `question` says that the name has no IPv6 address
/// (RFC 6762 section 6.1). A legacy querier does not know this use of NSEC. A
/// host without an IPv4 address does not say what it lacks.
fn lacks_ipv6(addresses: &Addresses, question: &Question, legacy: bool) -> bool {
    !legacy
        && question.wants_ipv6
        && !question.known_ipv6
        && addresses.first_ipv6().is_none()
        && addresses.first_ipv4().is_some()
}

/// Write the answer to a question. `legacy` is true for a query from a port
/// other than 5353: the answer repeats the identifier and the question, has a
/// short time to live and no cache-flush bit (RFC 6762 section 6.7). The
/// addresses of the other family go in the additional section of a multicast
/// answer (RFC 6762 section 6.2).
///
/// Return `Some(0)` when nothing is left to answer, and `None` when the buffer
/// is too small.
pub(crate) fn write_answer(
    buffer: &mut [u8],
    name: &Name<'_>,
    addresses: &Addresses,
    question: &Question,
    legacy: bool,
) -> Option<usize> {
    let answer_ipv4 = question.wants_ipv4 && !question.known_ipv4;
    let answer_ipv6 = question.wants_ipv6 && !question.known_ipv6;
    let selected = |address: &IpAddr| match address {
        IpAddr::V4(_) => answer_ipv4,
        IpAddr::V6(_) => answer_ipv6,
    };
    let negative = lacks_ipv6(addresses, question, legacy);
    let answers = addresses.iter().filter(selected).count() as u16 + u16::from(negative);
    if answers == 0 {
        return Some(0);
    }
    // The other family is not an answer when the querier asked for it or
    // already knows it, and not at all for a legacy querier.
    let additional_ipv4 = !legacy && !question.wants_ipv4 && !question.known_ipv4;
    let additional_ipv6 = !legacy && !question.wants_ipv6 && !question.known_ipv6;
    let is_additional = |address: &IpAddr| match address {
        IpAddr::V4(_) => additional_ipv4,
        IpAddr::V6(_) => additional_ipv6,
    };
    let additional = addresses.iter().filter(is_additional).count() as u16;

    let (identifier, questions) = if legacy {
        (question.identifier, 1)
    } else {
        (0, 0)
    };
    let (class, time_to_live) = if legacy {
        (CLASS_INTERNET, TIME_TO_LIVE.min(LEGACY_TIME_TO_LIVE))
    } else {
        (CLASS_INTERNET | TOP_BIT, TIME_TO_LIVE)
    };

    let mut writer = Writer::new(buffer);
    writer.header(
        identifier,
        FLAGS_RESPONSE,
        [questions, answers, 0, additional],
    );
    if legacy {
        writer.name(name);
        writer.u16(question.first_type);
        writer.u16(CLASS_INTERNET);
    }
    let mut named = legacy;
    for address in addresses.iter().filter(selected) {
        if named {
            writer.address_record(address, class, time_to_live);
        } else {
            writer.name(name);
            writer.address_record_body(address, class, time_to_live);
            named = true;
        }
    }
    if negative {
        if named {
            writer.bytes(&[0xC0, HEADER_SIZE as u8]);
        } else {
            writer.name(name);
        }
        writer.no_ipv6_record(HEADER_SIZE, class, time_to_live);
    }
    for address in addresses.iter().filter(is_additional) {
        writer.address_record(address, class, time_to_live);
    }
    writer.finish()
}

#[cfg(test)]
mod tests {
    use core::assert_matches;

    use super::*;
    use alloc::vec::Vec;

    fn addresses() -> Addresses {
        let mut addresses = Addresses::new();
        addresses.push(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)));
        addresses.push(IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 7)));
        addresses
    }

    fn query(name: &[u8], question_type: u16, class: u16) -> Vec<u8> {
        let mut packet = alloc::vec![0x12, 0x34, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        packet.push(name.len() as u8);
        packet.extend_from_slice(name);
        packet.extend_from_slice(&[5, b'l', b'o', b'c', b'a', b'l', 0]);
        packet.extend_from_slice(&question_type.to_be_bytes());
        packet.extend_from_slice(&class.to_be_bytes());
        packet
    }

    fn question(event: Event) -> Question {
        match event {
            Event::Question(question) => question,
            other => panic!("expected a question, got {other:?}"),
        }
    }

    #[test]
    fn a_question_for_the_name_is_read_without_regard_to_case() {
        let name = Name::new("Xila-A1B2C3");
        let packet = query(b"xILA-a1b2c3", TYPE_A, CLASS_INTERNET);
        let question = question(read(&packet, &name, &addresses(), false));
        assert!(question.wants_ipv4 && !question.wants_ipv6 && !question.unicast);
        assert_eq!(question.identifier, 0x1234);
    }

    #[test]
    fn question_types_select_the_address_families() {
        let name = Name::new("host");
        for (question_type, ipv4, ipv6) in [
            (TYPE_A, true, false),
            (TYPE_AAAA, false, true),
            (TYPE_ANY, true, true),
        ] {
            let packet = query(b"host", question_type, CLASS_INTERNET);
            let question = question(read(&packet, &name, &addresses(), false));
            assert_eq!((question.wants_ipv4, question.wants_ipv6), (ipv4, ipv6));
        }
    }

    #[test]
    fn a_question_for_another_name_or_type_is_ignored() {
        let name = Name::new("host");
        let addresses = addresses();
        assert_eq!(
            read(
                &query(b"other", TYPE_A, CLASS_INTERNET),
                &name,
                &addresses,
                false
            ),
            Event::Ignore
        );
        // TXT.
        assert_eq!(
            read(
                &query(b"host", 16, CLASS_INTERNET),
                &name,
                &addresses,
                false
            ),
            Event::Ignore
        );
        // Class CHAOS.
        assert_eq!(
            read(&query(b"host", TYPE_A, 3), &name, &addresses, false),
            Event::Ignore
        );
    }

    #[test]
    fn the_unicast_bit_is_read() {
        let packet = query(b"host", TYPE_A, CLASS_INTERNET | TOP_BIT);
        assert!(question(read(&packet, &Name::new("host"), &addresses(), false)).unicast);
    }

    #[test]
    fn a_compressed_name_in_a_second_question_matches() {
        let name = Name::new("host");
        let mut packet = query(b"host", TYPE_A, CLASS_INTERNET);
        packet[5] = 2;
        // The second question: a pointer to the first name, type AAAA.
        packet.extend_from_slice(&[0xC0, 12, 0, 28, 0, 1]);
        let question = question(read(&packet, &name, &addresses(), false));
        assert!(question.wants_ipv4 && question.wants_ipv6);
        assert_eq!(question.first_type, TYPE_A);
    }

    #[test]
    fn a_pointer_loop_or_a_forward_pointer_is_rejected() {
        let name = Name::new("host");
        let mut packet = alloc::vec![0u8; 12];
        packet[5] = 1;
        // A pointer to itself.
        packet.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1]);
        assert_eq!(read(&packet, &name, &addresses(), false), Event::Ignore);
        // A pointer past the end and one into the header.
        for target in [200u8, 4] {
            let mut packet = alloc::vec![0u8; 12];
            packet[5] = 1;
            packet.extend_from_slice(&[0xC0, target, 0, 1, 0, 1]);
            assert_eq!(read(&packet, &name, &addresses(), false), Event::Ignore);
        }
    }

    #[test]
    fn truncated_and_oversized_labels_are_rejected() {
        let name = Name::new("host");
        let packet = query(b"host", TYPE_A, CLASS_INTERNET);
        for length in 0..packet.len() {
            assert_eq!(
                read(&packet[..length], &name, &addresses(), false),
                Event::Ignore
            );
        }
        // A label that claims more bytes than the message holds.
        let mut packet = alloc::vec![0u8; 12];
        packet[5] = 1;
        packet.extend_from_slice(&[63, b'a']);
        assert_eq!(read(&packet, &name, &addresses(), false), Event::Ignore);
    }

    #[test]
    fn a_known_answer_with_a_long_time_to_live_suppresses_the_answer() {
        let name = Name::new("host");
        let addresses = addresses();
        let mut packet = query(b"host", TYPE_ANY, CLASS_INTERNET);
        packet[7] = 2;
        for (address, ttl) in [
            (IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)), 100u32),
            (IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 7)), 20),
        ] {
            packet.extend_from_slice(&[0xC0, 12]);
            match address {
                IpAddr::V4(address) => {
                    packet.extend_from_slice(&[0, 1, 0, 1]);
                    packet.extend_from_slice(&ttl.to_be_bytes());
                    packet.extend_from_slice(&[0, 4]);
                    packet.extend_from_slice(&address.octets());
                }
                IpAddr::V6(address) => {
                    packet.extend_from_slice(&[0, 28, 0, 1]);
                    packet.extend_from_slice(&ttl.to_be_bytes());
                    packet.extend_from_slice(&[0, 16]);
                    packet.extend_from_slice(&address.octets());
                }
            }
        }
        let question = question(read(&packet, &name, &addresses, false));
        // The IPv4 answer is known with 100 s left. The IPv6 one has 20 s left,
        // less than half of 120 s, so it is still sent.
        assert!(question.known_ipv4);
        assert!(!question.known_ipv6);
        let mut buffer = [0u8; MAXIMUM_MESSAGE_SIZE];
        let length = write_answer(&mut buffer, &name, &addresses, &question, false).unwrap();
        assert_eq!(&buffer[6..8], [0, 1], "one answer: the IPv6 address");
        assert!(length > 12);
    }

    #[test]
    fn a_response_with_other_addresses_for_the_name_is_a_conflict() {
        let name = Name::new("host");
        let other = {
            let mut other = Addresses::new();
            other.push(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 99)));
            other
        };
        let mut buffer = [0u8; MAXIMUM_MESSAGE_SIZE];
        let length = write_announcement(&mut buffer, &name, &other).unwrap();
        assert_eq!(
            read(&buffer[..length], &name, &addresses(), false),
            Event::Conflict
        );
        // The same announcement from this host is no conflict.
        assert_eq!(read(&buffer[..length], &name, &other, false), Event::Ignore);
        // A goodbye record is no conflict.
        let mut goodbye = buffer;
        let ttl_position = length - 4 - 2 - 4;
        goodbye[ttl_position..ttl_position + 4].copy_from_slice(&0u32.to_be_bytes());
        assert_eq!(
            read(&goodbye[..length], &name, &addresses(), false),
            Event::Ignore
        );
    }

    #[test]
    fn a_competing_probe_is_a_conflict_and_this_hosts_probe_is_not() {
        let name = Name::new("host");
        let mut buffer = [0u8; MAXIMUM_MESSAGE_SIZE];
        let length = write_probe(&mut buffer, &name, &addresses()).unwrap();
        assert_eq!(
            read(&buffer[..length], &name, &addresses(), false),
            Event::Question(Question {
                identifier: 0,
                wants_ipv4: true,
                wants_ipv6: true,
                unicast: true,
                probe: true,
                first_type: TYPE_ANY,
                known_ipv4: false,
                known_ipv6: false,
                #[cfg(feature = "multicast_dns_services")]
                services: services::Question::default(),
            })
        );
        let mut other = Addresses::new();
        other.push(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 99)));
        // An owner of the name does not give it up for a probe.
        assert_matches!(
            read(&buffer[..length], &name, &other, false),
            Event::Question(_)
        );
        assert_eq!(
            read(&buffer[..length], &name, &other, true),
            Event::Conflict
        );
        assert_matches!(
            read(&buffer[..length], &name, &addresses(), true),
            Event::Question(_)
        );
    }

    #[test]
    fn a_multicast_answer_has_the_cache_flush_bit_and_the_other_family_as_additional() {
        let name = Name::new("host");
        let addresses = addresses();
        let packet = query(b"host", TYPE_A, CLASS_INTERNET);
        let question = question(read(&packet, &name, &addresses, false));
        let mut buffer = [0u8; MAXIMUM_MESSAGE_SIZE];
        let length = write_answer(&mut buffer, &name, &addresses, &question, false).unwrap();
        let answer = &buffer[..length];
        assert_eq!(&answer[0..2], [0, 0], "multicast answers have identifier 0");
        assert_eq!(read_u16(answer, 2), Some(FLAGS_RESPONSE));
        assert_eq!(read_u16(answer, 4), Some(0), "no question");
        assert_eq!(read_u16(answer, 6), Some(1), "one answer");
        assert_eq!(read_u16(answer, 10), Some(1), "one additional record");
        // The answer: the name, type A, class with the cache-flush bit.
        let after_name = 12 + 1 + 4 + 1 + 5 + 1;
        assert_eq!(read_u16(answer, after_name), Some(TYPE_A));
        assert_eq!(read_u16(answer, after_name + 2), Some(0x8001));
        assert_eq!(read_u32(answer, after_name + 4), Some(TIME_TO_LIVE));
        assert_eq!(&answer[after_name + 10..after_name + 14], [192, 0, 2, 7]);
        // The additional record is the IPv6 address, behind a name pointer.
        assert_eq!(&answer[after_name + 14..after_name + 16], [0xC0, 12]);
        assert_eq!(read_u16(answer, after_name + 16), Some(TYPE_AAAA));
    }

    #[test]
    fn a_legacy_answer_repeats_the_question_and_has_a_short_time_to_live() {
        let name = Name::new("host");
        let addresses = addresses();
        let packet = query(b"host", TYPE_AAAA, CLASS_INTERNET);
        let question = question(read(&packet, &name, &addresses, false));
        let mut buffer = [0u8; MAXIMUM_MESSAGE_SIZE];
        let length = write_answer(&mut buffer, &name, &addresses, &question, true).unwrap();
        let answer = &buffer[..length];
        assert_eq!(&answer[0..2], [0x12, 0x34]);
        assert_eq!(read_u16(answer, 4), Some(1));
        assert_eq!(read_u16(answer, 6), Some(1));
        assert_eq!(read_u16(answer, 10), Some(0));
        let record = 12 + 12 + 4;
        assert_eq!(&answer[record..record + 2], [0xC0, 12]);
        assert_eq!(read_u16(answer, record + 2), Some(TYPE_AAAA));
        assert_eq!(read_u16(answer, record + 4), Some(CLASS_INTERNET));
        assert_eq!(read_u32(answer, record + 6), Some(10));
    }

    #[test]
    fn a_question_for_a_missing_ipv6_address_gets_a_negative_answer() {
        let name = Name::new("host");
        let mut addresses = Addresses::new();
        addresses.push(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)));
        let packet = query(b"host", TYPE_AAAA, CLASS_INTERNET);
        let question = question(read(&packet, &name, &addresses, false));
        let mut buffer = [0u8; MAXIMUM_MESSAGE_SIZE];
        let length = write_answer(&mut buffer, &name, &addresses, &question, false).unwrap();
        // The NSEC record, then the IPv4 address as an additional record.
        let expected = [
            b"\0\0\x84\0\0\0\0\x01\0\0\0\x01".as_slice(),
            b"\x04host\x05local\0\0\x2f\x80\x01\0\0\0\x78\0\x05\xc0\x0c\0\x01\x40",
            b"\xc0\x0c\0\x01\x80\x01\0\0\0\x78\0\x04\xc0\0\x02\x07",
        ];
        assert_eq!(buffer[..length], expected.concat());
        assert_eq!(
            write_answer(&mut buffer, &name, &addresses, &question, true),
            Some(0),
            "a legacy querier"
        );
    }

    #[test]
    fn a_small_buffer_is_reported_and_never_overrun() {
        let name = Name::new("host");
        let mut buffer = [0u8; 20];
        assert_eq!(write_probe(&mut buffer, &name, &addresses()), None);
        assert_eq!(write_announcement(&mut buffer, &name, &addresses()), None);
    }

    #[test]
    fn unspecified_and_multicast_addresses_are_not_advertised() {
        let mut addresses = Addresses::new();
        addresses.push(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        addresses.push(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 251)));
        addresses.push(IpAddr::V6(Ipv6Addr::UNSPECIFIED));
        assert_eq!(addresses.iter().next(), None);
    }

    #[test]
    fn the_largest_message_fits_the_buffer() {
        // The longest label with the most addresses, all IPv6.
        let label = "a".repeat(63);
        let name = Name::new(&label);
        let mut addresses = Addresses::new();
        for index in 0..MAXIMUM_ADDRESSES as u16 {
            addresses.push(IpAddr::V6(Ipv6Addr::new(
                0x2001,
                0xdb8,
                0,
                0,
                0,
                0,
                0,
                index + 1,
            )));
        }
        let mut buffer = [0u8; MAXIMUM_MESSAGE_SIZE];
        assert!(write_probe(&mut buffer, &name, &addresses).is_some());
        assert!(write_announcement(&mut buffer, &name, &addresses).is_some());
    }

    #[test]
    fn a_conflict_in_the_additional_section_of_a_response_is_detected() {
        let name = Name::new("host");
        let mut packet = alloc::vec![0, 0, 0x84, 0, 0, 0, 0, 0, 0, 0, 0, 1];
        packet.push(4);
        packet.extend_from_slice(b"host");
        packet.extend_from_slice(&[5, b'l', b'o', b'c', b'a', b'l', 0]);
        packet.extend_from_slice(&TYPE_A.to_be_bytes());
        packet.extend_from_slice(&(CLASS_INTERNET | TOP_BIT).to_be_bytes());
        packet.extend_from_slice(&TIME_TO_LIVE.to_be_bytes());
        packet.extend_from_slice(&4u16.to_be_bytes());
        packet.extend_from_slice(&[192, 0, 2, 99]);
        assert_eq!(read(&packet, &name, &addresses(), false), Event::Conflict);
    }

    #[test]
    fn a_nonzero_response_code_is_ignored() {
        let name = Name::new("host");
        let mut packet = query(b"host", TYPE_A, CLASS_INTERNET);
        packet[3] = 1;
        assert_eq!(read(&packet, &name, &addresses(), false), Event::Ignore);
    }
}
