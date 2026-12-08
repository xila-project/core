//! A multicast DNS responder: the board is reachable as `<host name>.local`.
//!
//! The responder serves A and AAAA records for one name on one interface.
//! It uses one multicast rate limit for all records. It answers unicast-bit
//! queries without the periodic multicast refresh from RFC 6762 section 5.4.
//! It sends no negative NSEC records (section 6.1) and treats competing
//! probes as conflicts without the tie-break procedure (section 8.2).
//! It handles known answers within one query packet. DNS service discovery,
//! reverse lookups and caching of other hosts' records are outside its scope.
//! See [Core #1128](https://github.com/xila-project/core/issues/1128) for the
//! remaining address responder work.
//!
//! See [0349](../../../documentation/decisions/0349-write-a-minimal-multicast-dns-responder.md)
//! for the implementation decision and size measurements.

pub(crate) mod configuration;
pub(crate) mod message;
mod service;

pub use service::Service;
