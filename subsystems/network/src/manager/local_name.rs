//! The lookup of a name that ends with `.local`, with multicast DNS.
//!
//! The lookup is a one-shot query (RFC 6762 section 5.1) from a temporary UDP
//! socket. It needs no group membership, no task and no responder. Any host of
//! the local network can answer. See decision record 0417.

use alloc::vec::Vec;
use core::{
    future::poll_fn,
    task::{Context, Poll},
    time::Duration,
};

use embassy_futures::select::{Either, select};
use io_error::ResolveError;
use smoltcp::{
    socket::udp,
    wire::{self, IpCidr, IpEndpoint},
};

use super::{add_udp_socket, context::SocketContext, stack::Stack};
use crate::{
    DnsQueryKind, IpAddress, ResolveResult,
    multicast_dns::{
        HOP_LIMIT, PORT, groups,
        message::{Addresses, query::Query},
    },
};

const BOTH: DnsQueryKind = DnsQueryKind::A.union(DnsQueryKind::Aaaa);

/// The time after each query. RFC 6762 section 5.2 asks for at least one second
/// and then for longer times. Their sum is the time limit of a lookup.
const WAITS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(2),
];

/// The size of a DNS message without extensions. A larger answer is dropped.
const RECEIVE_PAYLOAD_SIZE: usize = 512;
const RECEIVE_PACKET_COUNT: usize = 4;

/// One query to each multicast group.
const TRANSMIT_PACKET_COUNT: usize = 2;

/// The part of `host` before `.local`, or `None` for another name. RFC 6762
/// section 3 reserves these names for multicast DNS.
pub(super) fn strip_local(host: &str) -> Option<&str> {
    const SUFFIX: &str = ".local";
    let host = host.strip_suffix('.').unwrap_or(host);
    let (name, suffix) = host.split_at_checked(host.len().checked_sub(SUFFIX.len())?)?;
    suffix.eq_ignore_ascii_case(SUFFIX).then_some(name)
}

/// Ask the local network for the addresses of `<name>.local`. Return the IPv4
/// addresses first. A question about both families asks only for those that the
/// interface has: a connection to the other family waits without an error.
/// Without an answer in five seconds, return `TimedOut`.
pub(super) async fn lookup(
    stack: &Stack,
    name: &str,
    kind: DnsQueryKind,
    identifier: u16,
) -> ResolveResult<Vec<IpAddress>> {
    let addresses = stack
        .with(|stack| Addresses::from(stack.interface.ip_addrs()))
        .await;
    let kind = match (addresses.first_ipv4(), addresses.first_ipv6()) {
        (None, None) => return Err(ResolveError::NetworkDown),
        (Some(_), None) if kind.contains(BOTH) => DnsQueryKind::A,
        (None, Some(_)) if kind.contains(BOTH) => DnsQueryKind::Aaaa,
        _ => kind,
    };
    let query = Query::new(name, kind, identifier)?;
    // The context removes the socket from the stack when it is dropped, also
    // when the caller cancels the lookup.
    let socket = add_udp_socket(
        stack,
        TRANSMIT_PACKET_COUNT * query.size,
        RECEIVE_PAYLOAD_SIZE,
        RECEIVE_PACKET_COUNT,
        TRANSMIT_PACKET_COUNT,
    )
    .await;
    bind(&socket).await?;
    for wait in WAITS {
        if !send(&socket, &query).await {
            return Err(ResolveError::NetworkDown);
        }
        let answer = poll_fn(|context| poll_answer(&socket, &query, context));
        if let Either::First(addresses) = select(answer, task::sleep(wait)).await {
            return Ok(addresses);
        }
    }
    Err(ResolveError::TimedOut)
}

async fn bind(context: &SocketContext) -> ResolveResult<()> {
    context
        .stack
        .with_mutable(|stack| {
            let mut port = stack.get_next_port().into_inner();
            if port == PORT {
                // A query from this port asks for a multicast answer.
                port = stack.get_next_port().into_inner();
            }
            let socket = stack.sockets.get_mut::<udp::Socket>(context.handle);
            socket.set_hop_limit(Some(HOP_LIMIT));
            socket.bind(port).map_err(|_| ResolveError::SystemIo)
        })
        .await
}

/// Queue the query for each multicast group that the interface can reach.
/// Return false when the interface is down or has no address.
async fn send(context: &SocketContext, query: &Query<'_>) -> bool {
    context
        .stack
        .with_mutable(|stack| {
            if !stack.is_available() {
                return false;
            }
            let addresses = Addresses::from(stack.interface.ip_addrs());
            let socket = stack.sockets.get_mut::<udp::Socket>(context.handle);
            let mut reachable = false;
            for (group, source) in groups(&addresses) {
                reachable = true;
                let mut metadata = udp::UdpMetadata::from(IpEndpoint::new(group, PORT));
                metadata.local_address = Some(source);
                // A full queue still holds the previous query.
                if let Ok(buffer) = socket.send(query.size, metadata) {
                    query.write(buffer);
                }
            }
            reachable
        })
        .await
}

/// Read the received messages up to the first answer to the query.
fn poll_answer(
    socket: &SocketContext,
    query: &Query<'_>,
    context: &mut Context<'_>,
) -> Poll<Vec<IpAddress>> {
    socket.stack.poll_with_mutable(context, |stack, context| {
        let subnets = stack.interface.ip_addrs();
        let socket = stack.sockets.get_mut::<udp::Socket>(socket.handle);
        while socket.can_recv() {
            if let Ok((packet, metadata)) = socket.recv()
                && is_local_responder(metadata.endpoint, subnets)
                && let Some(addresses) = query.read(packet)
            {
                return Poll::Ready(addresses);
            }
        }
        socket.register_recv_waker(context.waker());
        Poll::Pending
    })
}

/// Whether `peer` is the multicast DNS port of a host of the local network
/// (RFC 6762 sections 6 and 11). No router forwards a packet from a link-local
/// address.
fn is_local_responder(peer: IpEndpoint, subnets: &[IpCidr]) -> bool {
    let link_local = match peer.addr {
        wire::IpAddress::Ipv4(address) => address.is_link_local(),
        wire::IpAddress::Ipv6(address) => address.is_unicast_link_local(),
    };
    let on_link = |subnet: &IpCidr| subnet.contains_addr(&peer.addr);
    peer.port == PORT && (link_local || subnets.iter().any(on_link))
}

#[cfg(test)]
mod tests;
