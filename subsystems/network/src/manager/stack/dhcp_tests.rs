//! DHCP lease tests: the stack runs against a scripted DHCP server that lives
//! on a second smoltcp interface, joined to the stack by two packet queues.

extern crate std;

use super::*;
use core::cell::RefCell;
use smoltcp::{
    iface::{Config, Interface, SocketHandle},
    phy::{ChecksumCapabilities, DeviceCapabilities, RxToken, TxToken},
    socket::udp,
    storage::PacketMetadata,
    time::Instant,
    wire::{
        DhcpMessageType, DhcpPacket, DhcpRepr, HardwareAddress, IpAddress, IpCidr, IpEndpoint,
        Ipv4Address,
    },
};
use std::{collections::VecDeque, rc::Rc};

type Queue = Rc<RefCell<VecDeque<Vec<u8>>>>;

struct Wire {
    receive: Queue,
    transmit: Queue,
}

struct Receive(Vec<u8>);

impl RxToken for Receive {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

struct Transmit(Queue);

impl TxToken for Transmit {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
        let mut frame = vec![0; length];
        let result = f(&mut frame);
        self.0.borrow_mut().push_back(frame);
        result
    }
}

impl Device for Wire {
    type RxToken<'a> = Receive;
    type TxToken<'a> = Transmit;

    fn receive(&mut self, _: Instant) -> Option<(Receive, Transmit)> {
        let frame = self.receive.borrow_mut().pop_front()?;
        Some((Receive(frame), Transmit(self.transmit.clone())))
    }

    fn transmit(&mut self, _: Instant) -> Option<Transmit> {
        Some(Transmit(self.transmit.clone()))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.medium = Medium::Ethernet;
        capabilities.max_transmission_unit = 1514;
        capabilities.checksum = ChecksumCapabilities::default();
        capabilities
    }
}

const SERVER: Ipv4Address = Ipv4Address::new(10, 0, 0, 1);
const LEASED: Ipv4Address = Ipv4Address::new(10, 0, 0, 42);
const DOMAIN_NAME_SERVER: Ipv4Address = Ipv4Address::new(10, 0, 0, 53);
const RENEWED: Ipv4Address = Ipv4Address::new(10, 0, 0, 77);
const RENEWED_ROUTER: Ipv4Address = Ipv4Address::new(10, 0, 0, 2);
const RENEWED_DOMAIN_NAME_SERVER: Ipv4Address = Ipv4Address::new(10, 0, 0, 54);
const DOMAIN_NAME_PORT: u16 = 53;

struct Scenario {
    clock: &'static time::Manager<'static>,
    stack: StackInner,
    client_device: Wire,
    server: Interface,
    server_device: Wire,
    server_sockets: SocketSet<'static>,
    server_handle: SocketHandle,
    /// Receives the queries the stack sends to the DNS servers it learned.
    query_handle: SocketHandle,
    /// The last request the client sent, so the server can repeat an
    /// acknowledgement the way a renewal does.
    last_request: Option<(u32, EthernetAddress)>,
    /// What the scripted server offers; change them before running the scenario.
    offered_address: Ipv4Address,
    router: Option<Ipv4Address>,
    dns_server: Ipv4Address,
}

impl Scenario {
    fn new() -> Self {
        let clock = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let to_server: Queue = Default::default();
        let to_client: Queue = Default::default();
        let mut client_device = Wire {
            receive: to_client.clone(),
            transmit: to_server.clone(),
        };
        let mut server_device = Wire {
            receive: to_server,
            transmit: to_client,
        };

        let (_, controller) = crate::create_loopback_device();
        let now = crate::get_smoltcp_time(clock);
        let stack = StackInner::new("test", &mut client_device, controller, 1, now, clock);

        let mut server = Interface::new(
            Config::new(HardwareAddress::Ethernet(EthernetAddress([
                0x02, 0, 0, 0, 0, 0x02,
            ]))),
            &mut server_device,
            now,
        );
        server.update_ip_addrs(|addresses| {
            for address in [SERVER, RENEWED_DOMAIN_NAME_SERVER] {
                addresses
                    .push(IpCidr::new(IpAddress::Ipv4(address), 24))
                    .unwrap();
            }
        });
        let mut server_sockets = SocketSet::new(vec![]);
        let mut socket = udp::Socket::new(
            udp::PacketBuffer::new(vec![PacketMetadata::EMPTY; 4], vec![0; 2048]),
            udp::PacketBuffer::new(vec![PacketMetadata::EMPTY; 4], vec![0; 2048]),
        );
        socket.bind(67).unwrap();
        let server_handle = server_sockets.add(socket);
        let mut query_socket = udp::Socket::new(
            udp::PacketBuffer::new(vec![PacketMetadata::EMPTY; 4], vec![0; 2048]),
            udp::PacketBuffer::new(vec![PacketMetadata::EMPTY; 4], vec![0; 2048]),
        );
        query_socket.bind(DOMAIN_NAME_PORT).unwrap();
        let query_handle = server_sockets.add(query_socket);

        Self {
            clock,
            stack,
            client_device,
            server,
            server_device,
            server_sockets,
            server_handle,
            query_handle,
            last_request: None,
            offered_address: LEASED,
            router: Some(SERVER),
            dns_server: DOMAIN_NAME_SERVER,
        }
    }

    fn reply(
        &self,
        message_type: DhcpMessageType,
        transaction_id: u32,
        hardware_address: EthernetAddress,
    ) -> Vec<u8> {
        let reply = DhcpRepr {
            message_type,
            transaction_id,
            secs: 0,
            client_hardware_address: hardware_address,
            client_ip: Ipv4Address::UNSPECIFIED,
            your_ip: self.offered_address,
            server_ip: SERVER,
            router: self.router,
            subnet_mask: Some(Ipv4Address::new(255, 255, 255, 0)),
            relay_agent_ip: Ipv4Address::UNSPECIFIED,
            broadcast: false,
            requested_ip: None,
            client_identifier: None,
            server_identifier: Some(SERVER),
            parameter_request_list: None,
            dns_servers: Some([self.dns_server].iter().copied().collect()),
            max_size: None,
            lease_duration: Some(3600),
            renew_duration: None,
            rebind_duration: None,
            additional_options: &[],
        };
        let mut buffer = vec![0; reply.buffer_len()];
        reply
            .emit(&mut DhcpPacket::new_unchecked(&mut buffer[..]))
            .unwrap();
        buffer
    }

    fn send_reply(&mut self, buffer: &[u8]) {
        let mut metadata =
            udp::UdpMetadata::from(IpEndpoint::new(IpAddress::Ipv4(Ipv4Address::BROADCAST), 68));
        metadata.local_address = Some(IpAddress::Ipv4(SERVER));
        self.server_sockets
            .get_mut::<udp::Socket>(self.server_handle)
            .send_slice(buffer, metadata)
            .unwrap();
    }

    /// Answer every DISCOVER with an OFFER and every REQUEST with an ACK.
    fn serve(&mut self) {
        loop {
            let (message_type, transaction_id, hardware_address) = {
                let socket = self
                    .server_sockets
                    .get_mut::<udp::Socket>(self.server_handle);
                let Ok((payload, _)) = socket.recv() else {
                    return;
                };
                let packet = DhcpPacket::new_checked(payload).unwrap();
                let request = DhcpRepr::parse(&packet).unwrap();
                let message_type = match request.message_type {
                    DhcpMessageType::Discover => DhcpMessageType::Offer,
                    DhcpMessageType::Request => DhcpMessageType::Ack,
                    _ => continue,
                };
                (
                    message_type,
                    request.transaction_id,
                    request.client_hardware_address,
                )
            };
            self.last_request = Some((transaction_id, hardware_address));
            let buffer = self.reply(message_type, transaction_id, hardware_address);
            self.send_reply(&buffer);
        }
    }

    /// Acknowledge the client's last request again with the offered values as
    /// they are now, which is what a renewal looks like to the client.
    fn renew(&mut self) {
        let (transaction_id, hardware_address) = self.last_request.unwrap();
        let buffer = self.reply(DhcpMessageType::Ack, transaction_id, hardware_address);
        self.send_reply(&buffer);
    }

    fn run(&mut self) {
        for _ in 0..20 {
            self.stack.poll(&mut self.client_device);
            let now = crate::get_smoltcp_time(self.clock);
            self.server
                .poll(now, &mut self.server_device, &mut self.server_sockets);
            self.serve();
            self.server
                .poll(now, &mut self.server_device, &mut self.server_sockets);
        }
    }

    fn addresses(&self) -> Vec<IpCidr> {
        self.stack.interface.ip_addrs().to_vec()
    }

    /// Hand the stack a lease the way a configured DHCP event does, as when the
    /// client renews with different parameters without being deconfigured.
    fn apply_lease(&mut self, address: Ipv4Address, router: Option<Ipv4Address>, dns: Ipv4Address) {
        self.stack
            .apply_dhcp_lease(Ipv4Cidr::new(address, 24), router, vec![dns]);
    }

    /// The destinations of the queries the server received since the last call.
    fn received_query_destinations(&mut self) -> Vec<IpAddress> {
        let socket = self
            .server_sockets
            .get_mut::<udp::Socket>(self.query_handle);
        let mut destinations = Vec::new();
        while let Ok((_, metadata)) = socket.recv() {
            destinations.push(metadata.local_address.unwrap());
        }
        destinations
    }

    fn default_routes(&self) -> Vec<smoltcp::iface::Route> {
        let mut routes = Vec::new();
        self.stack
            .interface
            .routes()
            .get_default_ipv4_route()
            .into_iter()
            .for_each(|route| routes.push(route));
        routes
    }
}

fn leased_cidr() -> IpCidr {
    IpCidr::new(IpAddress::Ipv4(LEASED), 24)
}

fn static_cidr() -> IpCidr {
    IpCidr::new(IpAddress::Ipv4(Ipv4Address::new(192, 168, 50, 5)), 24)
}

#[test]
fn lease_applies_the_address_route_and_dns_servers() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    let routes = scenario.default_routes();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].via_router, IpAddress::Ipv4(SERVER));
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(DOMAIN_NAME_SERVER)]
    );
}

#[test]
fn a_lost_first_request_is_repeated_after_the_offer_limit() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.stack.poll(&mut scenario.client_device);
    assert_eq!(scenario.client_device.transmit.borrow().len(), 1);
    scenario.client_device.transmit.borrow_mut().clear();

    let sent = crate::get_smoltcp_time(scenario.clock);
    let StackInner {
        interface, sockets, ..
    } = &mut scenario.stack;
    let delay = interface.poll_delay(sent, sockets).unwrap();
    assert!(delay <= DHCP_OFFER_LIMIT);
    assert!(delay + smoltcp::time::Duration::from_secs(1) > DHCP_OFFER_LIMIT);
}

#[test]
fn disabling_dhcp_removes_the_socket_and_exactly_what_the_lease_added() {
    let mut scenario = Scenario::new();
    scenario.stack.add_ip_address(static_cidr()).unwrap();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();
    assert_eq!(scenario.addresses(), vec![static_cidr(), leased_cidr()]);

    scenario.stack.set_dhcp_state(false).unwrap();

    assert!(!scenario.stack.get_dhcp_state());
    assert_eq!(scenario.addresses(), vec![static_cidr()]);
    assert!(scenario.default_routes().is_empty());
    assert!(scenario.stack.get_dns_servers().is_empty());
    assert_eq!(scenario.stack.sockets.iter().count(), 0);
}

#[test]
fn a_deconfigured_lease_is_removed_and_a_new_one_is_applied_again() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();
    assert_eq!(scenario.addresses(), vec![leased_cidr()]);

    let handle = scenario.stack.dhcp_socket.unwrap();
    scenario
        .stack
        .sockets
        .get_mut::<dhcpv4::Socket>(handle)
        .reset();
    scenario.stack.poll(&mut scenario.client_device);

    assert!(scenario.addresses().is_empty());
    assert!(scenario.default_routes().is_empty());
    assert!(scenario.stack.get_dns_servers().is_empty());
    assert!(scenario.stack.get_dhcp_state());

    scenario.run();
    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    assert_eq!(scenario.default_routes().len(), 1);
}

#[test]
fn a_lease_check_keeps_the_lease_until_a_server_answers() {
    let mut scenario = Scenario::new();
    assert_eq!(scenario.stack.check_dhcp_lease(), Err(Kind::InvalidState));
    scenario.stack.set_dhcp_state(true).unwrap();
    // Without a lease, there is nothing to remove after the limit.
    scenario.stack.check_dhcp_lease().unwrap();
    assert_eq!(scenario.stack.dhcp_check_limit, None);
    scenario.run();

    scenario.last_request = None;
    scenario.stack.check_dhcp_lease().unwrap();
    // The server did not answer yet.
    for _ in 0..3 {
        scenario.stack.poll(&mut scenario.client_device);
        assert_eq!(scenario.addresses(), vec![leased_cidr()]);
        assert_eq!(scenario.default_routes().len(), 1);
        assert_eq!(scenario.stack.get_dns_servers().len(), 1);
    }
    scenario.run();
    assert!(scenario.last_request.is_some(), "the client did not ask");
    assert_eq!(scenario.stack.dhcp_check_limit, None);
    assert_eq!(scenario.addresses(), vec![leased_cidr()]);

    // Another network.
    scenario.offered_address = RENEWED;
    scenario.router = Some(RENEWED_ROUTER);
    scenario.stack.check_dhcp_lease().unwrap();
    scenario.run();
    assert_eq!(
        scenario.addresses(),
        vec![IpCidr::new(IpAddress::Ipv4(RENEWED), 24)]
    );
    assert_eq!(
        scenario.default_routes()[0].via_router,
        IpAddress::Ipv4(RENEWED_ROUTER)
    );
}

#[test]
fn a_lease_check_without_an_answer_removes_the_lease() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    scenario.stack.check_dhcp_lease().unwrap();
    scenario.stack.poll(&mut scenario.client_device);
    assert_eq!(scenario.addresses(), vec![leased_cidr()]);

    scenario.stack.dhcp_check_limit = Some(crate::get_smoltcp_time(scenario.clock));
    scenario.stack.poll(&mut scenario.client_device);
    assert!(scenario.addresses().is_empty());
    assert!(scenario.default_routes().is_empty());
    assert!(scenario.stack.get_dns_servers().is_empty());
    assert!(scenario.stack.get_dhcp_state());

    // The client still asks.
    scenario.run();
    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
}

#[test]
fn static_configuration_is_kept_when_the_lease_comes_and_goes() {
    let mut scenario = Scenario::new();
    let static_router = Ipv4Address::new(192, 168, 50, 1);
    let static_server = IpAddress::Ipv4(Ipv4Address::new(192, 168, 50, 2));
    scenario.stack.add_ip_address(static_cidr()).unwrap();
    scenario
        .stack
        .interface
        .routes_mut()
        .add_default_ipv4_route(static_router)
        .unwrap();
    scenario.stack.add_dns_server(static_server.into()).unwrap();

    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    // A static default route and a full DNS server list win over the lease.
    let routes = scenario.default_routes();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].via_router, IpAddress::Ipv4(static_router));
    assert_eq!(scenario.stack.get_dns_servers()[0], static_server);

    scenario.stack.set_dhcp_state(false).unwrap();

    assert_eq!(scenario.addresses(), vec![static_cidr()]);
    let routes = scenario.default_routes();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].via_router, IpAddress::Ipv4(static_router));
    assert_eq!(scenario.stack.get_dns_servers(), [static_server]);
}

#[test]
fn a_lease_without_a_router_adds_no_route() {
    let mut scenario = Scenario::new();
    scenario.router = None;
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    assert!(scenario.default_routes().is_empty());
}

#[test]
fn enabling_dhcp_twice_keeps_one_socket() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    let handle = scenario.stack.dhcp_socket;
    scenario.stack.set_dhcp_state(true).unwrap();

    assert_eq!(scenario.stack.dhcp_socket, handle);
    assert_eq!(scenario.stack.sockets.iter().count(), 1);

    scenario.stack.set_dhcp_state(false).unwrap();
    scenario.stack.set_dhcp_state(false).unwrap();
    assert!(!scenario.stack.get_dhcp_state());
    assert_eq!(scenario.stack.sockets.iter().count(), 0);
}

fn other_static_cidr() -> IpCidr {
    IpCidr::new(IpAddress::Ipv4(Ipv4Address::new(172, 16, 0, 5)), 24)
}

fn add_static(scenario: &mut Scenario, cidr: IpCidr) {
    scenario.stack.add_ip_address(cidr).unwrap();
}

#[test]
fn a_renewed_lease_replaces_the_previous_one_without_accumulating() {
    let mut scenario = Scenario::new();
    add_static(&mut scenario, static_cidr());
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();
    assert_eq!(scenario.addresses(), vec![static_cidr(), leased_cidr()]);

    // A different address, router and DNS server without a deconfiguration
    // in between, while the static address takes one of the two slots.
    scenario.apply_lease(RENEWED, Some(RENEWED_ROUTER), RENEWED_DOMAIN_NAME_SERVER);

    assert_eq!(
        scenario.addresses(),
        vec![static_cidr(), IpCidr::new(IpAddress::Ipv4(RENEWED), 24)]
    );
    let routes = scenario.default_routes();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].via_router, IpAddress::Ipv4(RENEWED_ROUTER));
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(RENEWED_DOMAIN_NAME_SERVER)]
    );

    scenario.stack.set_dhcp_state(false).unwrap();
    assert_eq!(scenario.addresses(), vec![static_cidr()]);
    assert!(scenario.default_routes().is_empty());
    assert!(scenario.stack.get_dns_servers().is_empty());
}

#[test]
fn an_identical_renewal_changes_nothing() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    scenario.apply_lease(LEASED, Some(SERVER), DOMAIN_NAME_SERVER);

    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    assert_eq!(scenario.default_routes().len(), 1);
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(DOMAIN_NAME_SERVER)]
    );
}

#[test]
fn a_lease_arriving_with_a_full_address_table_applies_nothing() {
    let mut scenario = Scenario::new();
    let statics = [static_cidr(), other_static_cidr()];
    assert_eq!(statics.len(), IFACE_MAX_ADDR_COUNT);
    for cidr in statics {
        add_static(&mut scenario, cidr);
    }

    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    assert_eq!(scenario.addresses(), statics.to_vec());
    assert!(scenario.default_routes().is_empty());
    assert!(scenario.stack.get_dns_servers().is_empty());
    assert!(scenario.stack.dhcp_lease.as_ref().unwrap().pending);

    // Polling again with no free slot changes nothing.
    scenario.run();
    assert_eq!(scenario.addresses(), statics.to_vec());
    assert!(scenario.default_routes().is_empty());

    // Once a slot is free the lease is installed by the next poll. The DHCP
    // client sends no event for it, as it reports a lease only when it changes.
    scenario.stack.remove_ip_address(1);
    scenario.run();

    assert_eq!(scenario.addresses(), vec![static_cidr(), leased_cidr()]);
    assert_eq!(scenario.default_routes().len(), 1);
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(DOMAIN_NAME_SERVER)]
    );
    assert!(!scenario.stack.dhcp_lease.as_ref().unwrap().pending);
}

#[test]
fn a_pending_lease_is_dropped_when_dhcp_is_disabled() {
    let mut scenario = Scenario::new();
    add_static(&mut scenario, static_cidr());
    add_static(&mut scenario, other_static_cidr());
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();
    assert!(scenario.stack.dhcp_lease.as_ref().unwrap().pending);

    scenario.stack.set_dhcp_state(false).unwrap();
    scenario.stack.remove_ip_address(1);
    scenario.run();

    assert!(scenario.stack.dhcp_lease.is_none());
    assert_eq!(scenario.addresses(), vec![static_cidr()]);
}

#[test]
fn a_renewal_with_new_parameters_is_applied_through_the_dhcp_socket() {
    let mut scenario = Scenario::new();
    add_static(&mut scenario, static_cidr());
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();
    assert_eq!(scenario.addresses(), vec![static_cidr(), leased_cidr()]);

    scenario.offered_address = RENEWED;
    scenario.router = Some(RENEWED_ROUTER);
    scenario.dns_server = RENEWED_DOMAIN_NAME_SERVER;
    scenario.renew();
    scenario.run();

    assert_eq!(
        scenario.addresses(),
        vec![static_cidr(), IpCidr::new(IpAddress::Ipv4(RENEWED), 24)]
    );
    let routes = scenario.default_routes();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].via_router, IpAddress::Ipv4(RENEWED_ROUTER));
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(RENEWED_DOMAIN_NAME_SERVER)]
    );
}

#[test]
fn an_identical_renewal_through_the_dhcp_socket_changes_nothing() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    scenario.renew();
    scenario.run();

    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    assert_eq!(scenario.default_routes().len(), 1);
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(DOMAIN_NAME_SERVER)]
    );
}

#[test]
fn removing_a_lease_entry_by_index_ends_the_lease_ownership_of_it() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    // The caller removes each entry the lease added and adds the same one
    // statically; disabling DHCP must keep those.
    scenario.stack.remove_dns_server(0).unwrap();
    scenario
        .stack
        .add_dns_server(DOMAIN_NAME_SERVER.into())
        .unwrap();
    scenario.stack.remove_route(0).unwrap();
    scenario
        .stack
        .add_route(crate::Route::new_default_ipv4(SERVER.octets()))
        .unwrap();
    scenario.stack.remove_ip_address(0).unwrap();
    add_static(&mut scenario, leased_cidr());

    scenario.stack.set_dhcp_state(false).unwrap();

    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    let routes = scenario.default_routes();
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].via_router, IpAddress::Ipv4(SERVER));
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(DOMAIN_NAME_SERVER)]
    );
}

#[test]
fn a_removed_lease_entry_is_not_removed_again_when_the_lease_ends() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();
    scenario.stack.remove_dns_server(0).unwrap();
    scenario.stack.remove_ip_address(0).unwrap();

    // The same values arrive from elsewhere without going through the stack
    // methods; the lease no longer owns them, so it must not remove them.
    scenario
        .stack
        .interface
        .update_ip_addrs(|addresses| addresses.push(leased_cidr()).unwrap());
    scenario
        .stack
        .dns_servers
        .push(IpAddress::Ipv4(DOMAIN_NAME_SERVER));

    scenario.stack.set_dhcp_state(false).unwrap();

    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(DOMAIN_NAME_SERVER)]
    );
    assert!(scenario.default_routes().is_empty());
}

#[test]
fn adding_a_static_entry_equal_to_a_lease_entry_takes_it_over() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    add_static(&mut scenario, leased_cidr());
    scenario
        .stack
        .add_dns_server(DOMAIN_NAME_SERVER.into())
        .unwrap();
    scenario
        .stack
        .add_route(crate::Route::new_default_ipv4(SERVER.octets()))
        .unwrap();

    // No duplicates are added.
    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    assert_eq!(scenario.stack.get_dns_servers().len(), 1);
    assert_eq!(scenario.default_routes().len(), 1);

    scenario.stack.set_dhcp_state(false).unwrap();

    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    assert_eq!(scenario.default_routes().len(), 1);
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(DOMAIN_NAME_SERVER)]
    );
}

#[test]
fn taking_over_the_lease_route_keeps_the_callers_lifetimes() {
    let mut scenario = Scenario::new();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    let mut route = crate::Route::new_default_ipv4(SERVER.octets());
    route.preferred_until = Some(core::time::Duration::from_secs(30));
    route.expires_at = Some(core::time::Duration::from_secs(60));
    scenario.stack.add_route(route).unwrap();

    assert_eq!(scenario.stack.get_route_count(), 1);
    assert!(scenario.stack.get_route(0) == Some(route));
}

#[test]
fn a_static_address_identical_to_the_leased_one_is_kept_and_not_claimed() {
    let mut scenario = Scenario::new();
    add_static(&mut scenario, static_cidr());
    scenario.offered_address = Ipv4Address::new(192, 168, 50, 5);
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    // No duplicate address, but the route and DNS server still apply.
    assert_eq!(scenario.addresses(), vec![static_cidr()]);
    assert_eq!(scenario.default_routes().len(), 1);
    assert_eq!(
        scenario.stack.get_dns_servers(),
        [IpAddress::Ipv4(DOMAIN_NAME_SERVER)]
    );

    scenario.stack.set_dhcp_state(false).unwrap();

    assert_eq!(scenario.addresses(), vec![static_cidr()]);
    assert!(scenario.default_routes().is_empty());
    assert!(scenario.stack.get_dns_servers().is_empty());
}

#[test]
fn an_existing_dns_socket_sends_queries_to_the_leased_server() {
    let mut scenario = Scenario::new();
    scenario.dns_server = SERVER;
    scenario.stack.get_dns_socket_handle();

    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();
    scenario
        .stack
        .start_dns_query("example.org", DnsQueryKind::A)
        .unwrap();
    scenario.run();

    assert_eq!(
        scenario.received_query_destinations(),
        vec![IpAddress::Ipv4(SERVER)]
    );
}

#[test]
fn queries_follow_a_renewed_lease_and_stop_after_it_is_removed() {
    let mut scenario = Scenario::new();
    scenario.dns_server = SERVER;
    scenario.stack.get_dns_socket_handle();
    scenario.stack.set_dhcp_state(true).unwrap();
    scenario.run();

    // The renewal arrives through the DHCP socket and replaces the server.
    scenario.offered_address = RENEWED;
    scenario.dns_server = RENEWED_DOMAIN_NAME_SERVER;
    scenario.renew();
    scenario.run();
    scenario
        .stack
        .start_dns_query("example.org", DnsQueryKind::A)
        .unwrap();
    scenario.run();

    let destinations = scenario.received_query_destinations();
    assert!(!destinations.is_empty());
    assert!(
        destinations
            .iter()
            .all(|destination| *destination == IpAddress::Ipv4(RENEWED_DOMAIN_NAME_SERVER))
    );

    // Without the lease the resolver has no server left to ask.
    scenario.stack.set_dhcp_state(false).unwrap();
    assert!(scenario.stack.get_dns_servers().is_empty());
}

#[test]
fn a_router_that_is_not_unicast_is_not_installed() {
    let mut scenario = Scenario::new();
    scenario.apply_lease(LEASED, Some(Ipv4Address::BROADCAST), DOMAIN_NAME_SERVER);
    assert_eq!(scenario.addresses(), vec![leased_cidr()]);
    assert!(scenario.default_routes().is_empty());
}
