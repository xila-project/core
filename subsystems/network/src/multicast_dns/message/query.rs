//! The question about the addresses of another host, and the reader of its
//! answer.

use alloc::vec::Vec;
use core::net::IpAddr;
use io_error::ResolveError;

use super::{
    CLASS_INTERNET, HEADER_SIZE, MAXIMUM_HOST_NAME_LENGTH, Name, TOP_BIT, TYPE_A, TYPE_AAAA,
    Writer, read_record, read_u16, record_address,
};
use crate::{DnsQueryKind, IpAddress, ResolveResult};

/// The longest name in a message, with the length bytes.
const MAXIMUM_NAME_SIZE: usize = 255;

/// The most addresses of one family in the result.
const MAXIMUM_FAMILY_ADDRESSES: usize = 4;

const RECORD_TYPES: [(DnsQueryKind, u16); 2] =
    [(DnsQueryKind::A, TYPE_A), (DnsQueryKind::Aaaa, TYPE_AAAA)];

/// The question about the addresses of one name.
pub(crate) struct Query<'a> {
    name: Name<'a>,
    kind: DnsQueryKind,
    identifier: u16,
    /// The size of the message.
    pub size: usize,
}

impl<'a> Query<'a> {
    pub(crate) fn new(name: &'a str, kind: DnsQueryKind, identifier: u16) -> ResolveResult<Self> {
        let kind = kind & (DnsQueryKind::A | DnsQueryKind::Aaaa);
        if kind.is_empty() {
            return Err(ResolveError::UnsupportedQuery);
        }
        let name = Name::new(name);
        let mut name_size = 1;
        for label in name.labels() {
            if label.is_empty() || label.len() > MAXIMUM_HOST_NAME_LENGTH {
                return Err(ResolveError::InvalidName);
            }
            name_size += 1 + label.len();
        }
        if name_size > MAXIMUM_NAME_SIZE {
            return Err(ResolveError::NameTooLong);
        }
        // A pointer replaces the name in the second question.
        let second_question = if kind.bits().count_ones() == 2 { 6 } else { 0 };
        Ok(Self {
            name,
            kind,
            identifier,
            size: HEADER_SIZE + name_size + 4 + second_question,
        })
    }

    /// Write the message. `buffer` has `size` bytes.
    pub(crate) fn write(&self, buffer: &mut [u8]) {
        let mut writer = Writer::new(buffer);
        let count = self.kind.bits().count_ones() as u16;
        writer.header(self.identifier, 0, [count, 0, 0, 0]);
        let mut first = true;
        for (kind, record_type) in RECORD_TYPES {
            if !self.kind.contains(kind) {
                continue;
            }
            if first {
                writer.name(&self.name);
                first = false;
            } else {
                writer.bytes(&[0xC0, HEADER_SIZE as u8]);
            }
            writer.u16(record_type);
            writer.u16(CLASS_INTERNET);
        }
    }

    /// The addresses in an answer to this query. `None` when the message is
    /// malformed, does not belong to the query or has no usable address.
    pub(crate) fn read(&self, packet: &[u8]) -> Option<Vec<IpAddress>> {
        // The bits for a response, the operation and the error.
        const FLAGS_MASK: u16 = 0xF80F;
        const RESPONSE: u16 = 0x8000;
        if read_u16(packet, 0)? != self.identifier || read_u16(packet, 2)? & FLAGS_MASK != RESPONSE
        {
            return None;
        }
        let mut position = HEADER_SIZE;
        for _ in 0..read_u16(packet, 4)? {
            position = self.name.read(packet, position)?.1 + 4;
        }
        let mut record_count = 0;
        for section in [6, 8, 10] {
            record_count += u32::from(read_u16(packet, section)?);
        }

        let mut addresses = Vec::new();
        let mut ipv4_count = 0;
        // Each record moves the position forward, so the size of the packet
        // limits the loop.
        for _ in 0..record_count {
            let record = read_record(packet, &self.name, position)?;
            position = record.end;
            if !record.matches_name
                || record.class & !TOP_BIT != CLASS_INTERNET
                || record.time_to_live == 0
                || !RECORD_TYPES.iter().any(|&(kind, record_type)| {
                    record_type == record.record_type && self.kind.contains(kind)
                })
            {
                continue;
            }
            let Some(address) = record_address(record.record_type, record.data) else {
                continue;
            };
            // Another host cannot be at such an address.
            if address.is_unspecified() || address.is_multicast() || address.is_loopback() {
                continue;
            }
            let (address, family) = match address {
                IpAddr::V4(address) if address.is_broadcast() => continue,
                IpAddr::V4(address) => (IpAddress::from(address.octets()), 0..ipv4_count),
                IpAddr::V6(address) => (
                    IpAddress::from(address.octets()),
                    ipv4_count..addresses.len(),
                ),
            };
            if family.len() == MAXIMUM_FAMILY_ADDRESSES
                || addresses[family.clone()].contains(&address)
            {
                continue;
            }
            ipv4_count += usize::from(matches!(address, IpAddress::IPv4(_)));
            addresses.insert(family.end, address);
        }
        (!addresses.is_empty()).then_some(addresses)
    }
}

/// Read a packet as the answer to a query for `kind` with the identifier of the
/// packet, for the fuzz harness.
#[cfg(feature = "fuzzing")]
pub(crate) fn read_answer(packet: &[u8], kind: DnsQueryKind) -> Option<Vec<IpAddress>> {
    let query = Query::new("homeassistant", kind, read_u16(packet, 0)?).ok()?;
    let mut buffer = alloc::vec![0; query.size];
    query.write(&mut buffer);
    query.read(packet)
}

#[cfg(test)]
mod tests;
