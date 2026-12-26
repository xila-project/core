//! The DNS-SD records of the services of this board (RFC 6763).
//!
//! A service has the instance name `<host name>.<type>.local` and three
//! records: a pointer from the type to the instance (PTR), the host and the
//! port (SRV) and the text (TXT). An answer has the three records of each
//! service that the question selects, and the addresses of the host. Thus a
//! client needs one question to find and to use a service.

use super::{
    Addresses, CLASS_ANY, CLASS_INTERNET, Event, FLAGS_RESPONSE, HEADER_SIZE, LEGACY_TIME_TO_LIVE,
    MAXIMUM_ADDRESSES, MAXIMUM_HOST_NAME_LENGTH, MAXIMUM_MESSAGE_SIZE, Name, TIME_TO_LIVE, TOP_BIT,
    TYPE_ANY, Writer, lacks_ipv6, read_record, read_u16,
};
use crate::multicast_dns::configuration::is_valid_host_name;

const TYPE_POINTER: u16 = 12;
const TYPE_TEXT: u16 = 16;
const TYPE_SERVICE: u16 = 33;

/// The name that lists the service types of all hosts (RFC 6763 section 9).
const ENUMERATION: &str = "_services._dns-sd._udp";

/// The most services: one bit of a [`Selection`] for each.
pub(crate) const MAXIMUM_SERVICES: usize = u8::BITS as usize;

/// Each IPv6 link carries a message of this size in one packet.
pub(crate) const MAXIMUM_SERVICE_MESSAGE_SIZE: usize = 1232;

/// A network service of this board, for
/// [`Service::with_announcements`](crate::multicast_dns::Service::with_announcements).
#[derive(Clone, Copy, Debug)]
pub struct Announcement {
    /// The service type and the protocol, for example `_http._tcp`.
    pub service_type: &'static str,
    /// The TCP or UDP port of the service.
    pub port: u16,
    /// The `key=value` strings of the TXT record, 1 to 255 bytes each. Each
    /// host of the local network can read them.
    pub text: &'static [&'static str],
}

impl Announcement {
    fn is_valid(&self) -> bool {
        self.service_type
            .strip_prefix('_')
            .and_then(|service_type| service_type.split_once('.'))
            .is_some_and(|(name, protocol)| {
                // RFC 6335 section 5.1 limits a service name to 15 bytes.
                name.len() <= 15 && is_valid_host_name(name) && matches!(protocol, "_tcp" | "_udp")
            })
            && self.port != 0
            && self.text.iter().all(|text| matches!(text.len(), 1..=255))
    }

    /// The size of the data of the TXT record. It is never empty.
    fn text_size(&self) -> usize {
        let size: usize = self.text.iter().map(|text| 1 + text.len()).sum();
        size.max(1)
    }
}

/// Each PTR record points from one of these names to the next.
const NAME_KINDS: [NameKind; 3] = [NameKind::Enumeration, NameKind::Type, NameKind::Instance];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameKind {
    Enumeration,
    Type,
    Instance,
}

impl NameKind {
    fn name<'a>(self, host: &Name<'a>, service: &Announcement) -> Name<'a> {
        match self {
            Self::Enumeration => Name::new(ENUMERATION),
            Self::Type => Name::new(service.service_type),
            Self::Instance => Name {
                service: service.service_type.as_bytes(),
                ..*host
            },
        }
    }

    fn has_record(self, record_type: u16) -> bool {
        record_type == TYPE_ANY
            || match self {
                Self::Enumeration | Self::Type => record_type == TYPE_POINTER,
                Self::Instance => matches!(record_type, TYPE_SERVICE | TYPE_TEXT),
            }
    }
}

/// One bit for each service, for each of [`NAME_KINDS`].
type Selection = [u8; NAME_KINDS.len()];

/// The questions about the services in one message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Question {
    /// The records to send.
    selection: Selection,
    /// The name and the service of the first question. The answer to a legacy
    /// query repeats them.
    first: Option<(NameKind, usize)>,
}

impl Question {
    /// Call `f` for each set of records in this question: 0 for the list of the
    /// service types, 1 and more for a service.
    pub(crate) fn for_each(&self, mut f: impl FnMut(usize)) {
        let [enumerated, browsed, resolved] = self.selection;
        if enumerated != 0 {
            f(0);
        }
        for index in 0..MAXIMUM_SERVICES {
            if (browsed | resolved) & 1 << index != 0 {
                f(1 + index);
            }
        }
    }

    /// Keep the sets of records, numbered as in [`Self::for_each`], that `keep`
    /// accepts.
    pub(crate) fn retain(&mut self, keep: impl Fn(usize) -> bool) {
        let [enumerated, browsed, resolved] = &mut self.selection;
        if !keep(0) {
            *enumerated = 0;
        }
        for index in 0..MAXIMUM_SERVICES {
            if !keep(1 + index) {
                *browsed &= !(1 << index);
                *resolved &= !(1 << index);
            }
        }
    }
}

/// The valid services of the board.
#[derive(Clone, Copy, Default)]
pub(crate) struct Services {
    list: &'static [Announcement],
}

impl Services {
    /// Return `None` for an invalid service, two services of one type or too
    /// many records for one message.
    pub(crate) fn new(list: &'static [Announcement]) -> Option<Self> {
        let services = Self { list };
        let is_duplicate = |(index, service): (usize, &Announcement)| {
            list[..index].iter().any(|other| {
                other
                    .service_type
                    .eq_ignore_ascii_case(service.service_type)
            })
        };
        (list.len() <= MAXIMUM_SERVICES
            && list.iter().all(Announcement::is_valid)
            && !list.iter().enumerate().any(is_duplicate)
            && services.message_size(MAXIMUM_HOST_NAME_LENGTH) <= MAXIMUM_SERVICE_MESSAGE_SIZE)
            .then_some(services)
    }

    /// The size of the largest message for a host name of `label` bytes.
    pub(crate) fn message_size(&self, label: usize) -> usize {
        // A repeated question about the longest instance name, the enumeration
        // name and the addresses.
        let common = HEADER_SIZE + (label + 34) + 30 + MAXIMUM_ADDRESSES * (2 + 10 + 16);
        // The enumeration, PTR, SRV and TXT records. The type name is written
        // once, the host label twice.
        let service = |service: &Announcement| {
            (20 + service.service_type.len())
                + (15 + label)
                + (26 + label)
                + (12 + service.text_size())
        };
        let size = common + self.list.iter().map(service).sum::<usize>();
        size.max(MAXIMUM_MESSAGE_SIZE)
    }

    /// Add the questions about the services to `event`, the result of
    /// [`super::read`] for the same message, and find the conflicts with their
    /// names. `None` means that `event` does not change.
    pub(crate) fn read(
        &self,
        packet: &[u8],
        host: &Name<'_>,
        probing: bool,
        event: Event,
    ) -> Option<Event> {
        let mut question = match event {
            Event::Conflict => return None,
            Event::Question(question) => question,
            Event::Ignore => super::Question::default(),
        };
        let flags = read_u16(packet, 2)?;
        // Only a standard query or response without an error.
        if flags & 0x780F != 0 {
            return None;
        }
        let is_response = flags & 0x8000 != 0;
        let mut selection: Selection = [0; NAME_KINDS.len()];
        let mut first = None;
        let mut position = HEADER_SIZE;
        for _ in 0..read_u16(packet, 4)? {
            let start = position;
            let after_name = host.read(packet, start)?.1;
            let question_type = read_u16(packet, after_name)?;
            let class = read_u16(packet, after_name + 2)?;
            position = after_name + 4;
            if is_response || !matches!(class & !TOP_BIT, CLASS_INTERNET | CLASS_ANY) {
                continue;
            }
            for (index, service) in self.list.iter().enumerate() {
                for (kind, selected) in NAME_KINDS.into_iter().zip(&mut selection) {
                    if kind.has_record(question_type)
                        && kind.name(host, service).read(packet, start)?.0
                    {
                        *selected |= 1 << index;
                        question.unicast |= class & TOP_BIT != 0;
                        if first.is_none() {
                            first = Some((kind, index));
                            question.first_type = question_type;
                        }
                    }
                }
            }
        }

        let answers = u32::from(read_u16(packet, 6)?);
        let others = u32::from(read_u16(packet, 8)?) + u32::from(read_u16(packet, 10)?);
        for record_index in 0..answers + others {
            let start = position;
            let record = read_record(packet, host, start)?;
            position = record.end;
            let data = record.end - record.data.len();
            if record.class & !TOP_BIT != CLASS_INTERNET || record.time_to_live == 0 {
                continue;
            }
            for (index, service) in self.list.iter().enumerate() {
                let matches =
                    |kind: NameKind, position| kind.name(host, service).read(packet, position);
                // The answers of a query are the known answers.
                let is_known_answer = !is_response && record_index < answers;
                if record.record_type == TYPE_SERVICE && !is_known_answer {
                    if !matches(NameKind::Instance, start)?.0 {
                        continue;
                    }
                    let is_own = read_u16(packet, data + 4) == Some(service.port)
                        && host.read(packet, data + 6).is_some_and(|(same, _)| same);
                    if !is_own && (is_response || probing) {
                        return Some(Event::Conflict);
                    }
                    question.probe = true;
                } else if record.record_type == TYPE_POINTER
                    && is_known_answer
                    && record.time_to_live >= TIME_TO_LIVE / 2
                {
                    for (kinds, selected) in NAME_KINDS.windows(2).zip(&mut selection) {
                        if matches(kinds[0], start)?.0 && matches(kinds[1], data)?.0 {
                            *selected &= !(1 << index);
                        }
                    }
                }
            }
        }
        if selection == [0; NAME_KINDS.len()] {
            return None;
        }
        question.identifier = read_u16(packet, 0)?;
        question.services = Question { selection, first };
        Some(Event::Question(question))
    }

    /// Write a probe for the host name and for the name of each service.
    pub(crate) fn write_probe(
        &self,
        buffer: &mut [u8],
        host: &Name<'_>,
        addresses: &Addresses,
    ) -> Option<usize> {
        let mut writer = Writer::new(buffer);
        let services = self.list.len() as u16;
        let records = addresses.iter().count() as u16 + services;
        writer.header(0, 0, [1 + services, 0, records, 0]);
        let mut instances = [None; MAXIMUM_SERVICES];
        let mut question = |offset: &mut Option<usize>, name: &Name<'_>| {
            writer.shared_name(offset, name);
            writer.u16(TYPE_ANY);
            writer.u16(CLASS_INTERNET | TOP_BIT);
        };
        question(&mut None, host);
        for (service, offset) in self.list.iter().zip(&mut instances) {
            question(offset, &NameKind::Instance.name(host, service));
        }
        for address in addresses.iter() {
            writer.address_record(address, CLASS_INTERNET, TIME_TO_LIVE);
        }
        for (service, offset) in self.list.iter().zip(&mut instances) {
            writer.shared_name(offset, &NameKind::Instance.name(host, service));
            writer.service_record(host, service, CLASS_INTERNET, TIME_TO_LIVE);
        }
        writer.finish()
    }

    /// Write an unsolicited answer with all services and addresses.
    pub(crate) fn write_announcement(
        &self,
        buffer: &mut [u8],
        host: &Name<'_>,
        addresses: &Addresses,
    ) -> Option<usize> {
        let all = ((1u16 << self.list.len()) - 1) as u8;
        let question = super::Question {
            wants_ipv4: true,
            wants_ipv6: true,
            services: Question {
                selection: [0, all, 0],
                first: None,
            },
            ..super::Question::default()
        };
        self.write_answer(buffer, host, addresses, &question, false)
    }

    /// Write the answer to a question, as [`super::write_answer`] does.
    pub(crate) fn write_answer(
        &self,
        buffer: &mut [u8],
        host: &Name<'_>,
        addresses: &Addresses,
        question: &super::Question,
        legacy: bool,
    ) -> Option<usize> {
        let [enumerated, browsed, resolved] = question.services.selection;
        let selected = browsed | resolved;
        let asks_host = question.wants_ipv4 || question.wants_ipv6;
        if enumerated | selected == 0 {
            return super::write_answer(buffer, host, addresses, question, legacy);
        }
        // The addresses are answers if the message asks for the host too.
        let records = (enumerated.count_ones() + 3 * selected.count_ones()) as u16;
        let is_wanted = |address: &core::net::IpAddr| match address {
            core::net::IpAddr::V4(_) => !question.known_ipv4,
            core::net::IpAddr::V6(_) => !question.known_ipv6,
        };
        let count = addresses.iter().filter(is_wanted).count() as u16;
        let negative = lacks_ipv6(addresses, question, legacy);
        let (answers, additional) = match (asks_host, selected) {
            (true, _) => (records + count + u16::from(negative), 0),
            (false, 0) => (records, 0),
            (false, _) => (records, count),
        };
        let mut writer = Writer::new(buffer);
        writer.header(
            if legacy { question.identifier } else { 0 },
            FLAGS_RESPONSE,
            [u16::from(legacy), answers, 0, additional],
        );
        if legacy {
            let (kind, index) = question.services.first?;
            writer.name(&kind.name(host, self.list.get(index)?));
            writer.u16(question.first_type);
            writer.u16(CLASS_INTERNET);
        }
        // Other hosts have PTR records with the same name. Thus only the other
        // records replace what a client stored.
        let (unique_class, time_to_live) = if legacy {
            (CLASS_INTERNET, LEGACY_TIME_TO_LIVE)
        } else {
            (CLASS_INTERNET | TOP_BIT, TIME_TO_LIVE)
        };
        let mut enumeration = None;
        let mut target = None;
        for (index, service) in self.list.iter().enumerate() {
            let mut service_type = None;
            let type_name = NameKind::Type.name(host, service);
            if enumerated & 1 << index != 0 {
                writer.shared_name(&mut enumeration, &Name::new(ENUMERATION));
                let size = service.service_type.len() + 8;
                writer.record_header(TYPE_POINTER, CLASS_INTERNET, time_to_live, size);
                writer.shared_name(&mut service_type, &type_name);
            }
            if selected & 1 << index == 0 {
                continue;
            }
            writer.shared_name(&mut service_type, &type_name);
            let size = 1 + host.host.len() + 2;
            writer.record_header(TYPE_POINTER, CLASS_INTERNET, time_to_live, size);
            let instance = writer.length;
            writer.bytes(&[host.host.len() as u8]);
            writer.bytes(host.host);
            writer.shared_name(&mut service_type, &type_name);

            writer.pointer(instance);
            let host_offset = writer.service_record(host, service, unique_class, time_to_live);
            target.get_or_insert(host_offset);

            writer.pointer(instance);
            writer.record_header(TYPE_TEXT, unique_class, time_to_live, service.text_size());
            for text in service.text {
                writer.bytes(&[text.len() as u8]);
                writer.bytes(text.as_bytes());
            }
            if service.text.is_empty() {
                writer.bytes(&[0]);
            }
        }
        if asks_host || selected != 0 {
            for address in addresses.iter().filter(is_wanted) {
                writer.shared_name(&mut target, host);
                writer.address_record_body(address, unique_class, time_to_live);
            }
        }
        if negative {
            writer.shared_name(&mut target, host);
            writer.no_ipv6_record(target?, unique_class, time_to_live);
        }
        writer.finish()
    }
}

impl Writer<'_> {
    fn pointer(&mut self, offset: usize) {
        self.u16(0xC000 | offset as u16);
    }

    /// Write a pointer to `offset`, or the name and store its position there.
    fn shared_name(&mut self, offset: &mut Option<usize>, name: &Name<'_>) {
        match *offset {
            Some(offset) => self.pointer(offset),
            None => {
                *offset = Some(self.length);
                self.name(name);
            }
        }
    }

    fn record_header(&mut self, record_type: u16, class: u16, time_to_live: u32, size: usize) {
        self.u16(record_type);
        self.u16(class);
        self.bytes(&time_to_live.to_be_bytes());
        self.u16(size as u16);
    }

    /// Write a SRV record after its name. Return the position of the host name.
    /// It is not compressed (RFC 6762 section 18.14 for legacy answers).
    fn service_record(
        &mut self,
        host: &Name<'_>,
        service: &Announcement,
        class: u16,
        time_to_live: u32,
    ) -> usize {
        self.record_header(TYPE_SERVICE, class, time_to_live, 6 + host.host.len() + 8);
        // The priority and the weight.
        self.bytes(&[0; 4]);
        self.u16(service.port);
        let host_name = self.length;
        self.name(host);
        host_name
    }
}

#[cfg(test)]
mod tests;
