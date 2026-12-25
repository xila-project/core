//! A loopback link joins the lookup and a scripted host on one interface.

use alloc::{boxed::Box, vec, vec::Vec};
use core::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use smoltcp::phy::{Loopback, Medium};

use super::*;
use crate::{
    manager::{
        runner::{StackRunner, WakeSignal},
        stack::StackInner,
    },
    multicast_dns::{
        IPV4_GROUP, IPV6_GROUP,
        message::{Event, Name, read, write_answer},
    },
};

const IDENTIFIER: u16 = 0x1234;
const IPV6_HOST: Ipv6Addr = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 7);

fn ipv4_interface() -> IpCidr {
    IpCidr::new(wire::IpAddress::v4(192, 0, 2, 1), 24)
}

/// An interface with `addresses`, and its runner.
fn interface(addresses: &[IpCidr]) -> (Stack, StackRunner<Loopback>) {
    let time_manager = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let mut device = Loopback::new(Medium::Ip);
    let (_, controller) = crate::create_loopback_device();
    let now = crate::get_smoltcp_time(time_manager);
    let mut inner = StackInner::new("test", &mut device, controller, 1, now, time_manager);
    inner
        .interface
        .update_ip_addrs(|list| list.extend(addresses.iter().copied()));
    let signal = WakeSignal::default();
    let stack = Stack::new(inner, signal.clone());
    (stack.clone(), StackRunner::new(stack, device, signal))
}

/// A message that a scripted host sends, with its source address.
type Reply = (IpAddr, Vec<u8>);

/// Give each query to `answer` and send its replies. Never return.
async fn host(stack: &Stack, mut answer: impl FnMut(&[u8], wire::IpAddress) -> Vec<Reply>) {
    let context = add_udp_socket(stack, 4096, 2048, 8, 16).await;
    stack
        .with_mutable(|stack| {
            for group in [IpAddr::from(IPV4_GROUP), IPV6_GROUP.into()] {
                stack.interface.join_multicast_group(group).unwrap();
            }
            let socket = stack.sockets.get_mut::<udp::Socket>(context.handle);
            socket.bind(PORT).unwrap();
        })
        .await;
    poll_fn(|waker| {
        stack.poll_with_mutable(waker, |stack, waker| {
            let socket = stack.sockets.get_mut::<udp::Socket>(context.handle);
            while let Ok((packet, metadata)) = socket.recv() {
                let replies = answer(packet, metadata.local_address.unwrap());
                let mut destination = udp::UdpMetadata::from(metadata.endpoint);
                for (source, packet) in replies {
                    destination.local_address = Some(source.into());
                    socket.send_slice(&packet, destination).unwrap();
                }
            }
            socket.register_recv_waker(waker.waker());
            Poll::<()>::Pending
        })
    })
    .await;
}

/// Run a lookup against a scripted host.
async fn look_up(
    addresses: &[IpCidr],
    name: &str,
    answer: impl FnMut(&[u8], wire::IpAddress) -> Vec<Reply>,
) -> ResolveResult<Vec<IpAddress>> {
    let (stack, mut runner) = interface(addresses);
    let background = select(runner.run(), host(&stack, answer));
    match select(background, lookup(&stack, name, BOTH, IDENTIFIER)).await {
        Either::Second(result) => result,
        Either::First(_) => unreachable!("the runner and the host never end"),
    }
}

/// The answer of the responder of this crate, for a host with one address. It
/// has this address also if the query does not ask for its family.
fn responder_answer(query: &[u8], name: &str, address: IpAddr) -> Reply {
    let name = Name::new(name);
    let mut addresses = Addresses::new();
    addresses.push(address);
    let Event::Question(mut question) = read(query, &name, &addresses, false) else {
        panic!("not a question about the name");
    };
    (question.wants_ipv4, question.wants_ipv6) = (address.is_ipv4(), address.is_ipv6());
    let mut buffer = [0; 512];
    let length = write_answer(&mut buffer, &name, &addresses, &question, true).unwrap();
    (address, buffer[..length].to_vec())
}

#[test]
fn only_names_under_local_use_multicast_dns() {
    assert_eq!(strip_local("homeassistant.local"), Some("homeassistant"));
    assert_eq!(strip_local("HomeAssistant.LOCAL."), Some("HomeAssistant"));
    assert_eq!(strip_local("a.b.local"), Some("a.b"));
    for name in ["local", "example.com", "notlocal", "local.example", "", "é"] {
        assert_eq!(strip_local(name), None, "{name}");
    }
}

#[test]
fn only_port_5353_of_a_local_host_can_answer() {
    let subnets = [ipv4_interface()];
    for (peer, port, expected) in [
        (wire::IpAddress::v4(192, 0, 2, 9), PORT, true),
        (wire::IpAddress::v4(169, 254, 3, 4), PORT, true),
        (wire::IpAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 9), PORT, true),
        (wire::IpAddress::v4(192, 0, 2, 9), PORT + 1, false),
        (wire::IpAddress::v4(198, 51, 100, 9), PORT, false),
        (
            wire::IpAddress::v6(0x2001, 0xdb8, 0, 0, 0, 0, 0, 9),
            PORT,
            false,
        ),
    ] {
        let peer = IpEndpoint::new(peer, port);
        assert_eq!(is_local_responder(peer, &subnets), expected, "{peer}");
    }
}

#[task::test]
async fn a_host_answers_over_ipv4_and_other_answers_do_not_end_the_lookup() {
    let host = Ipv4Addr::new(192, 0, 2, 7);
    let false_host = Ipv4Addr::new(192, 0, 2, 66).into();
    let result = look_up(&[ipv4_interface()], "HomeAssistant", |query, group| {
        assert_eq!(group, wire::IpAddress::from(IPV4_GROUP));
        let (_, false_answer) = responder_answer(query, "homeassistant", false_host);
        let mut other_identifier = false_answer.clone();
        other_identifier[0] ^= 1;
        vec![
            (Ipv4Addr::new(198, 51, 100, 9).into(), false_answer),
            (false_host, other_identifier),
            (false_host, vec![0xFF; 40]),
            responder_answer(query, "homeassistant", host.into()),
        ]
    })
    .await;
    assert_eq!(result, Ok(vec![host.octets().into()]));
}

#[task::test]
async fn a_host_answers_over_ipv6() {
    let addresses = [IpCidr::new(
        wire::IpAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 1),
        64,
    )];
    let result = look_up(&addresses, "printer", |query, group| {
        assert_eq!(group, wire::IpAddress::from(IPV6_GROUP));
        vec![responder_answer(query, "printer", IPV6_HOST.into())]
    })
    .await;
    assert_eq!(result, Ok(vec![IPV6_HOST.octets().into()]));
}

#[task::test]
async fn an_address_that_the_interface_cannot_reach_does_not_end_the_lookup() {
    let host = Ipv4Addr::new(192, 0, 2, 7);
    let result = look_up(&[ipv4_interface()], "host", |query, _| {
        let (_, ipv6_only) = responder_answer(query, "host", IPV6_HOST.into());
        vec![
            (host.into(), ipv6_only),
            responder_answer(query, "host", host.into()),
        ]
    })
    .await;
    assert_eq!(result, Ok(vec![host.octets().into()]));
}

#[task::test]
async fn a_lookup_without_an_answer_ends_after_three_queries() {
    let mut queries = 0;
    let start = embassy_time::Instant::now();
    let result = look_up(&[ipv4_interface()], "absent", |_, _| {
        queries += 1;
        vec![]
    })
    .await;
    assert_eq!(result, Err(ResolveError::TimedOut));
    assert_eq!(queries, 3);
    assert!(start.elapsed() >= embassy_time::Duration::from_secs(5));
}

async fn socket_count(stack: &Stack) -> usize {
    stack.with(|stack| stack.sockets.iter().count()).await
}

#[task::test]
async fn an_interface_that_is_not_ready_is_a_missing_network() {
    let (stack, _) = interface(&[]);
    let result = lookup(&stack, "host", BOTH, IDENTIFIER).await;
    assert_eq!(result, Err(ResolveError::NetworkDown));

    let (stack, _) = interface(&[ipv4_interface()]);
    stack.with_mutable(|stack| stack.set_state(false)).await;
    let result = lookup(&stack, "host", BOTH, IDENTIFIER).await;
    assert_eq!(result, Err(ResolveError::NetworkDown));
    assert_eq!(socket_count(&stack).await, 0);
}

#[task::test]
async fn a_cancelled_lookup_removes_its_socket() {
    let (stack, _) = interface(&[ipv4_interface()]);
    let limit = async {
        task::sleep(Duration::from_millis(10)).await;
        assert_eq!(socket_count(&stack).await, 1);
    };
    let result = select(lookup(&stack, "host", BOTH, IDENTIFIER), limit).await;
    assert!(matches!(result, Either::Second(())));
    assert_eq!(socket_count(&stack).await, 0);
}
