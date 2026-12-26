//! A multicast DNS responder: the board is reachable as `<host name>.local`.
//!
//! The responder serves A and AAAA records for one name on one interface.
//! It answers a question for a missing AAAA record with NSEC (RFC 6762
//! section 6.1). It does not answer a question for a missing A record, nor one
//! for another type that the name does not have, for example TXT. It treats
//! competing probes as conflicts without the tie-break procedure
//! (section 8.2, [Core #1604](https://github.com/xila-project/core/issues/1604)).
//! It checks the addresses of the interface every ten seconds, so it misses a
//! link that is lost and returns with the same address between two checks, and
//! does not probe again.
//! It handles known answers within one query packet. Reverse lookups and
//! caching of other hosts' records are outside its scope. The feature
//! `multicast_dns_services` announces services (RFC 6763, decision 0420).
//! The separate feature `multicast_dns_lookup` asks for the addresses of other
//! hosts, in [`Manager::resolve`](crate::Manager::resolve).
//! See [0349](../../../documentation/decisions/0349-write-a-minimal-multicast-dns-responder.md)
//! for the implementation decision and size measurements, and
//! [0449](../../../documentation/decisions/0449-limit-multicast-dns-answers-for-each-record.md)
//! for the multicast times and the send queue, and
//! [0450](../../../documentation/decisions/0450-answer-negatively-for-a-missing-ipv6-address.md)
//! for the negative answer.

use core::net::{Ipv4Addr, Ipv6Addr};

use smoltcp::wire::IpAddress;

#[cfg(feature = "multicast_dns")]
pub(crate) mod configuration;
// The lookup of other hosts (`manager::local_name`) uses a part of this module.
#[cfg_attr(not(feature = "multicast_dns"), allow(dead_code))]
pub(crate) mod message;
#[cfg(feature = "multicast_dns")]
mod service;

#[cfg(feature = "multicast_dns_services")]
pub use message::services::Announcement;
#[cfg(feature = "multicast_dns")]
pub use service::Service;

/// The port of multicast DNS.
pub(crate) const PORT: u16 = 5353;

/// The IPv4 group of multicast DNS.
pub(crate) const IPV4_GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

/// The IPv6 group of multicast DNS.
pub(crate) const IPV6_GROUP: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 0xfb);

/// The hop limit of every message (RFC 6762 section 11).
pub(crate) const HOP_LIMIT: u8 = 255;

/// The multicast groups that `addresses` can reach, each with a source address.
pub(crate) fn groups(
    addresses: &message::Addresses,
) -> impl Iterator<Item = (IpAddress, IpAddress)> {
    [
        addresses
            .first_ipv4()
            .map(|address| (IPV4_GROUP.into(), address.into())),
        addresses
            .first_ipv6()
            .map(|address| (IPV6_GROUP.into(), address.into())),
    ]
    .into_iter()
    .flatten()
}
