//! Tests of the responder on an interface of its own, which records each frame
//! that it sends. A host that never answers address requests is any address of
//! the subnet that the interface does not have.

use alloc::{boxed::Box, vec::Vec};
use core::cell::RefCell;

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
use smoltcp::{
    phy::{Device, DeviceCapabilities, Loopback, Medium, PacketMeta, TxToken},
    time::Instant as SmoltcpInstant,
    wire::{EthernetFrame, EthernetProtocol, IpProtocol, Ipv4Packet, Ipv6Packet, UdpPacket},
};

use super::*;
use crate::{IpAddress as Address, IpCidr as Prefix, UdpMetadata};

/// The frames that the interface sent.
type Frames = Mutex<CriticalSectionRawMutex, RefCell<Vec<Vec<u8>>>>;

/// A loopback interface that records what it sends.
struct Tap {
    device: Loopback,
    sent: &'static Frames,
}

struct TapToken<'a> {
    token: <Loopback as Device>::TxToken<'a>,
    sent: &'static Frames,
}

impl TxToken for TapToken<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
        let sent = self.sent;
        self.token.consume(length, |buffer| {
            let result = f(buffer);
            sent.lock(|sent| sent.borrow_mut().push(buffer.to_vec()));
            result
        })
    }
}

impl Device for Tap {
    type RxToken<'a> = <Loopback as Device>::RxToken<'a>;
    type TxToken<'a> = TapToken<'a>;

    fn capabilities(&self) -> DeviceCapabilities {
        self.device.capabilities()
    }

    fn receive(&mut self, now: SmoltcpInstant) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let sent = self.sent;
        let (receive, token) = self.device.receive(now)?;
        Some((receive, TapToken { token, sent }))
    }

    fn transmit(&mut self, now: SmoltcpInstant) -> Option<Self::TxToken<'_>> {
        let sent = self.sent;
        let token = self.device.transmit(now)?;
        Some(TapToken { token, sent })
    }
}

/// The responder for `test-host.local` and a second host of its network.
struct Link {
    responder: Responder,
    /// A host that sends from port 5353.
    peer: UdpSocket,
    sent: &'static Frames,
}

/// The address of the interface, a second address that it has and an address
/// that no host has.
const OWN: [u8; 4] = [127, 0, 0, 1];
const PEER: [u8; 4] = [127, 0, 0, 2];
const SILENT: [u8; 4] = [127, 0, 0, 9];

fn group() -> Address {
    Address::from_smoltcp(&IPV4_GROUP.into())
}

/// A manager with one interface, named `name`, with these prefixes, and the
/// responder on it. Each test needs its own name.
async fn link(name: &'static str, prefixes: &[Prefix], services: Services) -> Link {
    let sent: &'static Frames = Box::leak(Box::new(Mutex::new(RefCell::new(Vec::new()))));
    let device = Tap {
        device: Loopback::new(Medium::Ethernet),
        sent,
    };
    let network = crate::tests::second_manager(name, device, prefixes).await;

    let label = String::from("test-host");
    let message_size = services.message_size(label.len());
    // The socket of the responder comes first, so it receives each datagram.
    let socket = open_socket(network, message_size).await.unwrap();
    let addresses = socket.interface_addresses().await;
    assert!(join_groups(&socket, &addresses).await);
    let mut peer = network.new_udp_socket(1024, 64, 1, 4, None).await.unwrap();
    peer.bind(Port::from_inner(PORT)).await.unwrap();

    Link {
        responder: Responder {
            network,
            time: crate::sntp::support::host_time_manager(),
            socket,
            label,
            addresses,
            services,
            multicast_times: MulticastTimes::new(Duration::ZERO),
            unicast_answers: (Duration::ZERO, 0),
            unicast_queued: false,
            transmit_deadline: None,
            scratch: alloc::vec![0u8; message_size].into_boxed_slice(),
        },
        peer,
        sent,
    }
}

fn ipv4_prefix() -> [Prefix; 2] {
    [Prefix::new_ipv4(OWN, 8), Prefix::new_ipv4(PEER, 8)]
}

/// A question about `test-host.local`.
fn question(question_type: u8, unicast: bool) -> Vec<u8> {
    question_for(b"\x09test-host\x05local\0", question_type, unicast)
}

/// A question about a name in its wire form.
fn question_for(name: &[u8], question_type: u8, unicast: bool) -> Vec<u8> {
    let mut packet = alloc::vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    packet.extend_from_slice(name);
    packet.extend_from_slice(&[0, question_type, if unicast { 0x80 } else { 0 }, 1]);
    packet
}

async fn send_from(socket: &mut UdpSocket, source: [u8; 4], destination: Address, packet: &[u8]) {
    let metadata = UdpMetadata::new(
        destination,
        Port::from_inner(PORT),
        Some(source.into()),
        PacketMeta::default(),
    );
    socket.write_to(packet, &metadata).await.unwrap();
}

/// The destination and the message of each response that the interface sent.
fn responses(sent: &Frames) -> Vec<(smoltcp::wire::IpAddress, Vec<u8>)> {
    let read = |frame: &Vec<u8>| {
        let frame = EthernetFrame::new_checked(frame.as_slice()).ok()?;
        let (destination, protocol, datagram) = match frame.ethertype() {
            EthernetProtocol::Ipv4 => {
                let packet = Ipv4Packet::new_checked(frame.payload()).ok()?;
                (
                    packet.dst_addr().into(),
                    packet.next_header(),
                    packet.payload(),
                )
            }
            EthernetProtocol::Ipv6 => {
                let packet = Ipv6Packet::new_checked(frame.payload()).ok()?;
                (
                    packet.dst_addr().into(),
                    packet.next_header(),
                    packet.payload(),
                )
            }
            _ => return None,
        };
        if protocol != IpProtocol::Udp {
            return None;
        }
        let datagram = UdpPacket::new_checked(datagram).ok()?;
        let message = datagram.payload();
        (message.get(2)? & 0x80 != 0).then(|| (destination, message.to_vec()))
    };
    sent.lock(|sent| sent.borrow().iter().filter_map(read).collect())
}

/// A host asks for a unicast answer and never answers the address request.
async fn ask_and_stay_silent(link: &mut Link) {
    let mut silent = link
        .responder
        .network
        .new_udp_socket(512, 64, 1, 1, None)
        .await
        .unwrap();
    silent.bind_ephemeral().await.unwrap();
    // A query from another port gets a unicast answer.
    let metadata = UdpMetadata::new(
        group(),
        Port::from_inner(PORT),
        Some(SILENT.into()),
        PacketMeta::default(),
    );
    silent
        .write_to(&question(1, false), &metadata)
        .await
        .unwrap();
    link.responder
        .listen(Duration::from_millis(100), false)
        .await;
    silent.close().await;
}

#[task::test]
async fn a_silent_host_does_not_stop_the_multicast_answers() {
    let mut link = link("silent0", &ipv4_prefix(), Services::default()).await;

    ask_and_stay_silent(&mut link).await;
    send_from(&mut link.peer, PEER, group(), &question(1, false)).await;
    // The stack waits at most one second before it uses the socket again.
    link.responder
        .listen(Duration::from_millis(1_500), false)
        .await;
    assert_eq!(responses(link.sent).len(), 1, "the multicast answer");

    ask_and_stay_silent(&mut link).await;
    assert!(link.responder.send_to_groups(true).await);
    link.responder
        .listen(Duration::from_millis(1_500), false)
        .await;
    assert_eq!(responses(link.sent).len(), 2, "the announcement");
}

#[task::test]
async fn a_probe_is_not_answered_behind_a_silent_host() {
    let mut link = link("probe0", &ipv4_prefix(), Services::default()).await;
    // The records are recent, so the probe could get a unicast answer.
    send_from(&mut link.peer, PEER, group(), &question(1, false)).await;
    link.responder
        .listen(Duration::from_millis(300), false)
        .await;
    ask_and_stay_silent(&mut link).await;

    let mut other = Addresses::new();
    other.push(core::net::Ipv4Addr::new(192, 0, 2, 99).into());
    let mut buffer = [0u8; message::MAXIMUM_MESSAGE_SIZE];
    let length = message::write_probe(&mut buffer, &Name::new("test-host"), &other).unwrap();
    send_from(&mut link.peer, PEER, group(), &buffer[..length]).await;
    link.responder
        .listen(Duration::from_millis(1_500), false)
        .await;

    let destinations: Vec<_> = responses(link.sent).into_iter().map(|r| r.0).collect();
    assert_eq!(destinations, [IPV4_GROUP.into(), IPV4_GROUP.into()]);
}

#[task::test]
async fn an_answer_on_one_group_does_not_delay_the_other_group() {
    let local = core::net::Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
    let prefixes = [
        Prefix::new_ipv4(OWN, 8),
        Prefix::new_ipv6(local.segments(), 64),
    ];
    let mut link = link("families0", &prefixes, Services::default()).await;

    send_from(&mut link.peer, PEER, group(), &question(1, false)).await;
    let metadata = UdpMetadata::new(
        Address::from_smoltcp(&IPV6_GROUP.into()),
        Port::from_inner(PORT),
        Some(Address::from_smoltcp(&local.into())),
        PacketMeta::default(),
    );
    link.peer
        .write_to(&question(1, false), &metadata)
        .await
        .unwrap();
    link.responder
        .listen(Duration::from_millis(200), false)
        .await;

    let destinations: Vec<_> = responses(link.sent).into_iter().map(|r| r.0).collect();
    assert_eq!(destinations.len(), 2);
    assert!(destinations.contains(&IPV4_GROUP.into()));
    assert!(destinations.contains(&IPV6_GROUP.into()));
}

#[task::test]
async fn a_unicast_question_about_an_old_record_gets_a_multicast_answer() {
    let mut link = link("refresh0", &ipv4_prefix(), Services::default()).await;

    for _ in 0..2 {
        send_from(&mut link.peer, PEER, group(), &question(1, true)).await;
        link.responder
            .listen(Duration::from_millis(200), false)
            .await;
    }

    let destinations: Vec<_> = responses(link.sent).into_iter().map(|r| r.0).collect();
    let peer = smoltcp::wire::IpAddress::v4(127, 0, 0, 2);
    assert_eq!(destinations, [IPV4_GROUP.into(), peer]);
}

#[task::test]
async fn a_question_for_an_ipv6_address_that_the_host_lacks_gets_an_answer() {
    let mut link = link("negative0", &ipv4_prefix(), Services::default()).await;

    send_from(&mut link.peer, PEER, group(), &question(28, false)).await;
    link.responder
        .listen(Duration::from_millis(200), false)
        .await;

    let sent = responses(link.sent);
    assert_eq!(sent.len(), 1);
    // One answer, and the two IPv4 addresses as additional records.
    assert_eq!(sent[0].1[4..12], [0, 0, 0, 1, 0, 0, 0, 2]);
    // The type of the first record, after its name.
    assert_eq!(sent[0].1[29..31], [0, 47]);
}

#[cfg(feature = "multicast_dns_services")]
static LIST: [Announcement; 1] = [Announcement {
    service_type: "_http._tcp",
    port: 80,
    text: &[],
}];

#[cfg(feature = "multicast_dns_services")]
#[task::test]
async fn an_announcement_does_not_delay_the_list_of_the_service_types() {
    let services = Services::new(&LIST).unwrap();
    let mut link = link("types0", &ipv4_prefix(), services).await;

    assert!(link.responder.send_to_groups(true).await);
    let list = b"\x09_services\x07_dns-sd\x04_udp\x05local\0";
    send_from(
        &mut link.peer,
        PEER,
        group(),
        &question_for(list, 12, false),
    )
    .await;
    link.responder
        .listen(Duration::from_millis(100), false)
        .await;

    assert_eq!(responses(link.sent).len(), 2);
}

#[cfg(feature = "multicast_dns_services")]
#[task::test]
async fn a_host_answer_does_not_delay_a_service_answer() {
    let services = Services::new(&LIST).unwrap();
    let mut link = link("services0", &ipv4_prefix(), services).await;

    let browse = question_for(b"\x05_http\x04_tcp\x05local\0", 12, false);
    for message in [question(1, false), browse] {
        send_from(&mut link.peer, PEER, group(), &message).await;
        link.responder
            .listen(Duration::from_millis(100), false)
            .await;
    }

    let sent = responses(link.sent);
    assert_eq!(sent.len(), 2);
    // PTR, SRV and TXT. The address was in the first answer.
    assert_eq!(sent[1].1[4..12], [0, 0, 0, 3, 0, 0, 0, 0]);
}
