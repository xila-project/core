//! Entry points for the fuzz harnesses in the repository `fuzz/` crate.
//!
//! The `fuzzing` feature enables this module. Firmware builds never enable it.

use alloc::string::String;
use core::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use core::time::Duration;

/// Parse an SNTP configuration file body. Returns the number of servers and
/// the resynchronization interval, or `None` when the file is rejected.
pub fn parse_sntp_configuration(text: &str) -> Option<(usize, Duration)> {
    crate::sntp::configuration::parse(text)
        .ok()
        .map(|configuration| (configuration.servers.len(), configuration.resync_interval))
}

/// The largest SNTP configuration file that the service reads.
pub const MAXIMUM_SNTP_CONFIGURATION_SIZE: usize =
    crate::sntp::configuration::MAXIMUM_CONFIGURATION_SIZE;

/// Parse a multicast DNS configuration file body. Returns `(enabled, host_name)`
/// or `None` when the file is rejected.
pub fn parse_multicast_dns_configuration(text: &str) -> Option<(bool, Option<String>)> {
    crate::multicast_dns::configuration::parse(text)
        .ok()
        .map(|configuration| (configuration.enabled, configuration.host_name))
}

/// Whether `label` is a valid multicast DNS host name label (RFC 1123).
pub fn is_valid_multicast_dns_host_name(label: &str) -> bool {
    crate::multicast_dns::configuration::is_valid_host_name(label)
}

/// The largest multicast DNS configuration file that the service reads.
pub const MAXIMUM_MULTICAST_DNS_CONFIGURATION_SIZE: usize =
    crate::multicast_dns::configuration::MAXIMUM_CONFIGURATION_SIZE;

/// Parse one frame that an application wrote to the MQTT client device. Returns
/// whether the device accepts the frame.
pub fn parse_mqtt_command(frame: &[u8]) -> bool {
    crate::mqtt::parse_command(frame)
}

/// Read a packet as the answer to a lookup of `homeassistant.local`. The low
/// bits of `control` select the record types of the query.
pub fn read_multicast_dns_answer(packet: &[u8], control: u8) {
    let kind = match control % 3 {
        0 => crate::DnsQueryKind::A,
        1 => crate::DnsQueryKind::A | crate::DnsQueryKind::Aaaa,
        _ => crate::DnsQueryKind::Aaaa,
    };
    if let Some(addresses) = crate::multicast_dns::message::query::read_answer(packet, kind) {
        assert!((1..=8).contains(&addresses.len()));
        assert!(addresses.is_sorted_by_key(|address| matches!(address, crate::IpAddress::IPv6(_))));
    }
}

/// Parse a multicast DNS packet and, when it asks for the test name, encode
/// both multicast and legacy unicast answers into a bounded buffer.
pub fn read_multicast_dns_message(packet: &[u8], probing: bool) {
    use crate::multicast_dns::{Announcement, message::services::Services};

    let services = Services::new(&[Announcement {
        service_type: "_http._tcp",
        port: 80,
        text: &["path=/"],
    }])
    .expect("the test service is valid");
    let name = crate::multicast_dns::message::Name::new("xila-010203");
    let mut addresses = crate::multicast_dns::message::Addresses::new();
    addresses.push(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 7)));
    addresses.push(IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 7)));

    let event = crate::multicast_dns::message::read(packet, &name, &addresses, probing);
    if let crate::multicast_dns::message::Event::Question(question) = services
        .read(packet, &name, probing, event)
        .unwrap_or(event)
    {
        let mut buffer = alloc::vec![0u8; services.message_size("xila-010203".len())];
        for legacy in [false, true] {
            services
                .write_answer(&mut buffer, &name, &addresses, &question, legacy)
                .expect("the buffer fits every answer");
        }
    }
}
