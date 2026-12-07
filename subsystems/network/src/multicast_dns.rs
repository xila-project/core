//! A multicast DNS responder: the board is reachable as `<host name>.local`.
//!
//! See [0346](../../../documentation/decisions/0346-write-a-minimal-multicast-dns-responder.md)
//! for the choice of an own responder over `edge-mdns`, and the size and
//! memory it costs.

pub(crate) mod configuration;
pub(crate) mod message;
mod service;

pub use service::Service;
