#![no_main]

use std::collections::VecDeque;

use libfuzzer_sys::fuzz_target;
use smoltcp::{
    iface::{Config, Interface, SocketSet},
    phy::{self, ChecksumCapabilities, Device, DeviceCapabilities, Medium},
    socket::dns,
    time::Instant,
    wire::{DnsQueryType, HardwareAddress, IpAddress, IpCidr, Ipv4Address},
};

const CLIENT: Ipv4Address = Ipv4Address::new(10, 0, 0, 2);
const SERVER: Ipv4Address = Ipv4Address::new(10, 0, 0, 1);
const NAME: &str = "example.com";

/// An IP device that keeps transmitted packets and delivers queued ones.
#[derive(Default)]
struct Wire {
    received: VecDeque<Vec<u8>>,
    transmitted: Vec<Vec<u8>>,
}

struct Receive(Vec<u8>);
struct Transmit<'a>(&'a mut Vec<Vec<u8>>);

impl phy::RxToken for Receive {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, function: F) -> R {
        function(&self.0)
    }
}

impl phy::TxToken for Transmit<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, function: F) -> R {
        let mut buffer = vec![0; length];
        let result = function(&mut buffer);
        self.0.push(buffer);
        result
    }
}

impl Device for Wire {
    type RxToken<'a> = Receive;
    type TxToken<'a> = Transmit<'a>;

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.medium = Medium::Ip;
        capabilities.max_transmission_unit = 1500;
        // The harness does not compute checksums for the injected response.
        capabilities.checksum = ChecksumCapabilities::ignored();
        capabilities
    }

    fn receive(&mut self, _: Instant) -> Option<(Receive, Transmit<'_>)> {
        let packet = self.received.pop_front()?;
        Some((Receive(packet), Transmit(&mut self.transmitted)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Transmit<'_>> {
        Some(Transmit(&mut self.transmitted))
    }
}

/// An IPv4 and UDP packet from the server port 53 to the client.
fn response(port: u16, payload: &[u8]) -> Vec<u8> {
    let udp_length = 8 + payload.len();
    let total_length = 20 + udp_length;
    let mut packet = Vec::with_capacity(total_length);
    packet.extend_from_slice(&[0x45, 0]);
    packet.extend_from_slice(&(total_length as u16).to_be_bytes());
    packet.extend_from_slice(&[0, 0, 0x40, 0, 64, 17, 0, 0]);
    packet.extend_from_slice(&SERVER.octets());
    packet.extend_from_slice(&CLIENT.octets());
    packet.extend_from_slice(&53u16.to_be_bytes());
    packet.extend_from_slice(&port.to_be_bytes());
    packet.extend_from_slice(&(udp_length as u16).to_be_bytes());
    packet.extend_from_slice(&[0, 0]);
    packet.extend_from_slice(payload);
    packet
}

// DNS responses from the network, parsed by the smoltcp 0.14 DNS socket that
// the network manager uses. The harness starts one query for `example.com`,
// takes the source port and transaction identifier from the query packet, and
// delivers the input as the response payload with that identifier. The first
// input byte selects an A or AAAA query.
fuzz_target!(|data: &[u8]| {
    let Some((&control, payload)) = data.split_first() else {
        return;
    };
    if payload.len() > 1400 {
        return;
    }
    let query_type = if control & 1 == 0 {
        DnsQueryType::A
    } else {
        DnsQueryType::Aaaa
    };

    let mut wire = Wire::default();
    let mut interface = Interface::new(Config::new(HardwareAddress::Ip), &mut wire, Instant::ZERO);
    interface.update_ip_addrs(|addresses| {
        addresses
            .push(IpCidr::new(IpAddress::Ipv4(CLIENT), 24))
            .unwrap();
    });
    let mut storage = [Default::default(); 1];
    let mut sockets = SocketSet::new(&mut storage[..]);
    let servers = [IpAddress::Ipv4(SERVER)];
    let handle = sockets.add(dns::Socket::new(&servers, vec![None]));
    let query = sockets
        .get_mut::<dns::Socket>(handle)
        .start_query(interface.context(), NAME, query_type)
        .expect("the query starts");
    interface.poll(Instant::ZERO, &mut wire, &mut sockets);

    let packet = wire.transmitted.pop().expect("the query is sent");
    let header = usize::from(packet[0] & 0x0f) * 4;
    let port = u16::from_be_bytes([packet[header], packet[header + 1]]);
    let identifier = [packet[header + 8], packet[header + 9]];

    let mut payload = payload.to_vec();
    if payload.len() >= 2 {
        payload[..2].copy_from_slice(&identifier);
    }
    wire.received.push_back(response(port, &payload));
    interface.poll(Instant::from_millis(10), &mut wire, &mut sockets);

    if let Ok(addresses) = sockets
        .get_mut::<dns::Socket>(handle)
        .get_query_result(query)
    {
        assert!(!addresses.is_empty(), "a completed query has addresses");
    }
});
