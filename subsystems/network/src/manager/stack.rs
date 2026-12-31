use super::runner::WakeSignal;
use crate::{DnsQueryKind, IpCidr, MacAddress, ResolveResult, Route};
use alloc::{boxed::Box, string::String, vec, vec::Vec};
use core::{
    net::IpAddr,
    task::{Context, Poll, Waker},
    time::Duration,
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use file_system::{DirectCharacterDevice, DirectSynchronousOperations};
use io_error::{Kind, ResolveError, Result};
use portable_atomic_util::Arc;
use smoltcp::{
    config::{DNS_MAX_SERVER_COUNT, IFACE_MAX_ADDR_COUNT},
    iface::{self, SocketHandle, SocketSet},
    phy::{Device, Medium},
    socket::{AnySocket, Socket, dhcpv4, dns, tcp},
    wire::{self, DnsQueryType, EthernetAddress, Ipv4Address, Ipv4Cidr},
};

/// The number of TCP sockets with a connection that did not end.
fn active_connections(sockets: &SocketSet<'_>) -> usize {
    sockets
        .iter()
        .filter(|(_, socket)| matches!(socket, Socket::Tcp(socket) if socket.is_active()))
        .count()
}

/// A DHCP lease and what it added to the stack, so that exactly that can be
/// removed again. Entries that were already present, such as static ones, are
/// never owned and are never touched. Ownership ends as soon as a caller
/// removes the entry or adds the same one statically.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DhcpLease {
    address: Ipv4Cidr,
    router: Option<Ipv4Address>,
    dns_servers: Vec<Ipv4Address>,
    /// The address table was full, so nothing of the lease is installed yet.
    /// The lease is installed as soon as an address slot is free, because the
    /// DHCP client reports an unchanged renewal only once.
    pending: bool,
    owns_address: bool,
    owns_route: bool,
    owned_dns_servers: Vec<Ipv4Address>,
}

impl DhcpLease {
    fn route(&self) -> Option<smoltcp::iface::Route> {
        self.router.map(smoltcp::iface::Route::new_ipv4_gateway)
    }
}

/// How long the DHCP client waits for an offer before it sends the next discover
/// message (core#1772). smoltcp waits 10 s, but the first message after the
/// radio starts is often lost. A server can test an address for up to 3 s before
/// it offers it, and smoltcp accepts an offer only for the last message, so the
/// time must be longer than 3 s.
const DHCP_OFFER_LIMIT: smoltcp::time::Duration = smoltcp::time::Duration::from_secs(4);

/// How long a lease check waits for a server before it removes the lease. The
/// DHCP client asks four times in this time.
const DHCP_CHECK_LIMIT: smoltcp::time::Duration = smoltcp::time::Duration::from_secs(15);

/// How long a listening socket waits for the end of a handshake (decision record
/// 0455). The limit does not apply to an established connection.
const HANDSHAKE_LIMIT: smoltcp::time::Duration = smoltcp::time::Duration::from_secs(10);

/// The first local port that the stack gives to a client.
const MINIMUM_LOCAL_PORT: u16 = 1025;

struct RetiredSocket {
    handle: SocketHandle,
    deadline: smoltcp::time::Instant,
    #[cfg(feature = "transport_layer_security")]
    _tls_slot: Option<crate::tls::ConnectionSlot>,
}

pub(crate) struct StackInner {
    pub name: String,
    pub is_up: bool,
    pub enabled: bool,
    pub interface: smoltcp::iface::Interface,
    pub controller: Box<dyn DirectCharacterDevice>,
    /// smoltcp stops the program when it is asked for the hardware address of
    /// an interface without Ethernet frames, so the stack keeps the medium.
    ethernet_frames: bool,
    pub sockets: smoltcp::iface::SocketSet<'static>,
    pub dhcp_socket: Option<smoltcp::iface::SocketHandle>,
    pub dns_socket: Option<SocketHandle>,
    pub dns_servers: Vec<smoltcp::wire::IpAddress>,
    dhcp_lease: Option<DhcpLease>,
    /// The end of the lease check that runs.
    dhcp_check_limit: Option<smoltcp::time::Instant>,
    pub maximum_transmission_unit: usize,
    pub maximum_burst_size: Option<usize>,
    pub next_local_port: u16,
    time_manager: &'static time::Manager<'static>,
    retired_sockets: Vec<RetiredSocket>,
    /// [`Self::limit_handshake`], after the first listener. Without a listener,
    /// the linker removes that code.
    pub handshake_limit: Option<fn(&mut Self, smoltcp::time::Instant)>,
    /// The incomplete handshake that the limit follows, and its deadline.
    handshake: Option<(SocketHandle, smoltcp::time::Instant)>,
}

#[derive(Clone)]
pub(crate) struct Stack {
    inner: Arc<Mutex<CriticalSectionRawMutex, StackInner>>,
    wake_signal: WakeSignal,
    time_manager: &'static time::Manager<'static>,
}

impl Stack {
    pub(crate) fn new(inner: StackInner, wake_signal: WakeSignal) -> Self {
        let time_manager = inner.time_manager;
        Stack {
            inner: Arc::new(Mutex::new(inner)),
            wake_signal,
            time_manager,
        }
    }

    pub(crate) fn time_manager(&self) -> &'static time::Manager<'static> {
        self.time_manager
    }

    /// Lock the inner stack asynchronously.
    pub(crate) async fn lock(
        &self,
    ) -> embassy_sync::mutex::MutexGuard<'_, CriticalSectionRawMutex, StackInner> {
        self.inner.lock().await
    }

    /// Signal the runner to wake up (call after modifying the stack outside of with_mutable).
    pub(crate) fn wake_runner(&self) {
        self.wake_signal.signal(());
    }

    pub(crate) async fn with<R, F: FnOnce(&StackInner) -> R>(&self, f: F) -> R {
        let stack = self.inner.lock().await;
        f(&stack)
    }

    pub(crate) async fn with_mutable<R, F: FnOnce(&mut StackInner) -> R>(&self, f: F) -> R {
        let mut stack = self.inner.lock().await;
        let r = f(&mut stack);
        // Wake the runner via signal
        self.wake_signal.signal(());
        r
    }

    pub(crate) async fn with_mutable_no_wake<R, F: FnOnce(&mut StackInner) -> R>(&self, f: F) -> R {
        let mut stack = self.inner.lock().await;
        f(&mut stack)
    }

    /// Run `f` unless another task holds the stack.
    #[cfg(feature = "tcp_client_device")]
    pub(crate) fn try_with<R>(&self, f: impl FnOnce(&StackInner) -> R) -> Option<R> {
        self.inner.try_lock().ok().map(|stack| f(&stack))
    }

    pub(crate) fn poll_with<R, F: FnOnce(&StackInner, &mut Context<'_>) -> Poll<R>>(
        &self,
        context: &mut Context<'_>,
        f: F,
    ) -> Poll<R> {
        let stack = core::task::ready!(core::pin::pin!(self.inner.lock()).poll(context));
        f(&stack, context)
    }

    fn poll_with_mutable_impl<R, F: FnOnce(&mut StackInner, &mut Context<'_>) -> Poll<R>>(
        &self,
        context: &mut core::task::Context<'_>,
        f: F,
        wake: bool,
    ) -> Poll<R> {
        let mut stack = core::task::ready!(core::pin::pin!(self.inner.lock()).poll(context));

        let r = f(&mut stack, context);
        if wake {
            // Wake the runner via signal
            self.wake_signal.signal(());
        }
        r
    }

    pub(crate) fn poll_with_mutable<R, F: FnOnce(&mut StackInner, &mut Context<'_>) -> Poll<R>>(
        &self,
        context: &mut core::task::Context<'_>,
        f: F,
    ) -> Poll<R> {
        self.poll_with_mutable_impl(context, f, true)
    }
}

impl StackInner {
    pub(crate) fn new(
        name: impl AsRef<str>,
        device: &mut (impl Device + 'static),
        controller_device: impl DirectCharacterDevice + 'static,
        random_seed: u64,
        now: smoltcp::time::Instant,
        time_manager: &'static time::Manager<'static>,
    ) -> Self {
        let capabilities = device.capabilities();

        let mut config = match capabilities.medium {
            Medium::Ethernet => {
                iface::Config::new(EthernetAddress([0x02, 0x00, 0x00, 0x00, 0x00, 0x01]).into())
            }
            #[cfg(any(feature = "ip_medium", test))]
            Medium::Ip => iface::Config::new(smoltcp::wire::HardwareAddress::Ip),
            // Another crate of the build may enable a smoltcp medium this
            // subsystem does not drive, such as IEEE 802.15.4, or the IP medium
            // without the `ip_medium` feature.
            #[allow(unreachable_patterns)]
            _ => unimplemented!("unsupported network medium"),
        };
        config.random_seed = random_seed;

        let interface = smoltcp::iface::Interface::new(config, device, now);

        let sockets = SocketSet::new(vec![]);

        let next_local_port =
            (random_seed % (u16::MAX - MINIMUM_LOCAL_PORT) as u64) as u16 + MINIMUM_LOCAL_PORT;

        StackInner {
            name: name.as_ref().into(),
            is_up: true,
            enabled: true,
            interface,
            controller: Box::new(controller_device),
            ethernet_frames: matches!(capabilities.medium, Medium::Ethernet),
            sockets,
            retired_sockets: Vec::new(),
            handshake_limit: None,
            handshake: None,
            dhcp_socket: None,
            dns_socket: None,
            dns_servers: Vec::with_capacity(DNS_MAX_SERVER_COUNT),
            dhcp_lease: None,
            dhcp_check_limit: None,
            maximum_transmission_unit: capabilities.max_transmission_unit,
            maximum_burst_size: capabilities.max_burst_size,
            next_local_port,
            time_manager,
        }
    }

    pub(crate) fn is_available(&self) -> bool {
        self.enabled && self.is_link_up()
    }

    pub(crate) fn is_link_up(&self) -> bool {
        controller_link_state(self.controller.as_ref(), self.is_up)
    }

    pub(crate) fn get_state(&self) -> bool {
        self.enabled
    }

    pub(crate) fn set_state(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub(crate) fn get_route(&mut self, index: usize) -> Option<Route> {
        let mut route = None;

        self.interface.routes_mut().update(|v| {
            if let Some(r) = v.get(index) {
                route = Some(*r);
            }
        });

        route.map(Route::from_smoltcp)
    }

    pub(crate) fn get_route_count(&mut self) -> usize {
        let mut count = 0;

        self.interface.routes_mut().update(|v| count = v.len());

        count
    }

    pub(crate) fn add_route(&mut self, route: Route) -> Result<()> {
        let route = route.into_smoltcp();
        // smoltcp stops the program at the first packet for such a gateway.
        if !route.via_router.is_unicast() {
            return Err(Kind::InvalidArgument);
        }
        if let Some(lease) = &mut self.dhcp_lease
            && lease.owns_route
            && lease.route().is_some_and(|owned| {
                owned.cidr == route.cidr && owned.via_router == route.via_router
            })
        {
            // The route is already installed: it now belongs to the caller,
            // with the caller's lifetimes replacing the lease's.
            lease.owns_route = false;
            self.interface.routes_mut().update(|v| {
                if let Some(installed) = v.iter_mut().find(|installed| {
                    installed.cidr == route.cidr && installed.via_router == route.via_router
                }) {
                    *installed = route;
                }
            });
            return Ok(());
        }

        let mut result = Ok(());

        self.interface
            .routes_mut()
            .update(|v| result = v.push(route).map_err(|_| Kind::NoBuffers));

        result
    }

    pub(crate) fn remove_route(&mut self, index: usize) -> Option<Route> {
        let mut route = None;

        self.interface.routes_mut().update(|v| {
            if index < v.len() {
                route = Some(v.remove(index));
            }
        });

        if let (Some(removed), Some(lease)) = (&route, &mut self.dhcp_lease)
            && lease.owns_route
            && lease.route().is_some_and(|owned| {
                owned.cidr == removed.cidr && owned.via_router == removed.via_router
            })
        {
            lease.owns_route = false;
        }

        route.map(Route::from_smoltcp)
    }

    pub(crate) fn get_dns_servers_count(&self) -> usize {
        self.dns_servers.len()
    }

    pub(crate) fn get_dns_server(&self, index: usize) -> Option<IpAddr> {
        self.dns_servers.get(index).copied().map(Into::into)
    }

    pub(crate) fn add_dns_server(&mut self, server: IpAddr) -> Result<()> {
        let server = server.into();
        if let wire::IpAddress::Ipv4(address) = server
            && let Some(lease) = &mut self.dhcp_lease
            && let Some(position) = lease
                .owned_dns_servers
                .iter()
                .position(|owned| *owned == address)
        {
            // The server is already in the list: it now belongs to the caller.
            lease.owned_dns_servers.remove(position);
            return Ok(());
        }

        if self.dns_servers.len() >= DNS_MAX_SERVER_COUNT {
            return Err(Kind::NoBuffers);
        }

        self.dns_servers.push(server);
        self.update_socket_dns_servers();
        Ok(())
    }

    pub(crate) fn remove_dns_server(&mut self, index: usize) -> Option<IpAddr> {
        if index >= self.dns_servers.len() {
            return None;
        }

        let server = self.dns_servers.remove(index);
        if let wire::IpAddress::Ipv4(address) = server
            && let Some(lease) = &mut self.dhcp_lease
            && let Some(position) = lease
                .owned_dns_servers
                .iter()
                .position(|owned| *owned == address)
        {
            lease.owned_dns_servers.remove(position);
        }
        self.update_socket_dns_servers();
        Some(server.into())
    }

    fn update_socket_dns_servers(&mut self) {
        if let Some(handle) = self.dns_socket {
            let socket = self.sockets.get_mut::<dns::Socket>(handle);
            socket.update_servers(&self.dns_servers);
        }
    }

    #[cfg(test)]
    pub(crate) fn get_dns_servers(&self) -> &[wire::IpAddress] {
        &self.dns_servers
    }

    pub(crate) fn set_dhcp_state(&mut self, enabled: bool) -> Result<()> {
        if enabled {
            // smoltcp stops the program for DHCP without Ethernet frames.
            self.require_ethernet_frames()?;
            if self.dhcp_socket.is_none() {
                let mut socket = dhcpv4::Socket::new();
                let mut retry = socket.get_retry_config();
                retry.discover_timeout = DHCP_OFFER_LIMIT;
                socket.set_retry_config(retry);
                let handle = self.sockets.add(socket);
                self.dhcp_socket = Some(handle);
            }
        } else if let Some(handle) = self.dhcp_socket.take() {
            self.sockets.remove(handle);
            self.dhcp_check_limit = None;
            self.remove_dhcp_lease();
        }
        Ok(())
    }

    /// Ask the network for a lease again, and keep the present one until a
    /// server answers. The same lease changes nothing, so the connections
    /// continue. Another lease replaces it. Without an answer in
    /// [`DHCP_CHECK_LIMIT`], the present lease is removed.
    ///
    /// smoltcp cannot verify a lease, so the DHCP client starts a complete
    /// exchange. A server usually offers a client the address that it has.
    pub(crate) fn check_dhcp_lease(&mut self) -> Result<()> {
        let handle = self.dhcp_socket.ok_or(Kind::InvalidState)?;
        self.sockets.get_mut::<dhcpv4::Socket>(handle).reset();
        if self.dhcp_lease.is_some() {
            self.dhcp_check_limit =
                Some(crate::get_smoltcp_time(self.time_manager) + DHCP_CHECK_LIMIT);
        }
        Ok(())
    }

    /// Apply a configured DHCP lease, replacing the previous one if it differs.
    ///
    /// The address is added with its prefix, the default route goes through the
    /// router and the DNS servers join the list the DNS socket resolves with.
    /// Anything the stack already holds (for example a static address) is kept
    /// as it is and is not owned by the lease.
    fn apply_dhcp_lease(
        &mut self,
        address: Ipv4Cidr,
        router: Option<Ipv4Address>,
        dns_servers: Vec<Ipv4Address>,
    ) {
        // smoltcp does not check the router of a server.
        let router = router.filter(|router| wire::IpAddress::Ipv4(*router).is_unicast());
        if let Some(lease) = &self.dhcp_lease
            && lease.address == address
            && lease.router == router
            && lease.dns_servers == dns_servers
        {
            return;
        }

        self.remove_dhcp_lease();

        self.install_dhcp_lease(DhcpLease {
            address,
            router,
            dns_servers,
            pending: false,
            owns_address: false,
            owns_route: false,
            owned_dns_servers: Vec::new(),
        });
    }

    /// Install a lease that owns nothing yet. When the address table is full
    /// the lease is kept as pending and installed by
    /// [`Self::retry_pending_dhcp_lease`] once a slot is free.
    fn install_dhcp_lease(&mut self, mut lease: DhcpLease) {
        let address = lease.address;
        let router = lease.router;

        let wire_address = wire::IpCidr::Ipv4(address);
        // An address that is already configured statically is kept and not owned.
        if !self.interface.ip_addrs().contains(&wire_address) {
            self.interface.update_ip_addrs(|addresses| {
                lease.owns_address = addresses.push(wire_address).is_ok();
            });
            if !lease.owns_address {
                // Without its address the lease is useless, and a route or DNS
                // server of another subnet would only misroute traffic.
                log::warning!(
                    "DHCP lease pending, the address table is full, address {}",
                    address.address()
                );
                lease.pending = true;
                self.dhcp_lease = Some(lease);
                return;
            }
        }
        lease.pending = false;

        if let Some(route) = lease.route()
            && self.interface.routes().get_default_ipv4_route().is_none()
        {
            self.interface.routes_mut().update(|routes| {
                lease.owns_route = routes.push(route).is_ok();
            });
            if !lease.owns_route {
                log::warning!("DHCP default route not applied, the route table is full");
            }
        }

        for server in lease.dns_servers.clone() {
            let wire_server = wire::IpAddress::Ipv4(server);
            if self.dns_servers.contains(&wire_server) {
                continue;
            }
            if self.dns_servers.len() >= DNS_MAX_SERVER_COUNT {
                log::warning!("DHCP DNS server not applied, the DNS server list is full");
                break;
            }
            self.dns_servers.push(wire_server);
            lease.owned_dns_servers.push(server);
        }
        self.update_socket_dns_servers();

        log::information!(
            "DHCP lease acquired, address {}, prefix {}, router {}, DNS servers {}",
            address.address(),
            address.prefix_len(),
            router.map_or_else(|| String::from("none"), |router| alloc::format!("{router}")),
            lease.owned_dns_servers.len()
        );

        self.dhcp_lease = Some(lease);
    }

    /// Install the pending lease if its address now fits. Returns whether it
    /// was installed.
    ///
    /// The DHCP client reports a lease only when it changes, so a renewal of
    /// the same lease would never bring a pending one back; this runs on every
    /// poll instead, and costs one comparison while nothing is pending.
    fn retry_pending_dhcp_lease(&mut self) -> bool {
        let Some(lease) = &self.dhcp_lease else {
            return false;
        };
        if !lease.pending {
            return false;
        }

        let fits = self.interface.ip_addrs().len() < IFACE_MAX_ADDR_COUNT
            || self
                .interface
                .ip_addrs()
                .contains(&wire::IpCidr::Ipv4(lease.address));
        if !fits {
            return false;
        }

        if let Some(lease) = self.dhcp_lease.take() {
            self.install_dhcp_lease(lease);
        }
        true
    }

    /// Remove exactly what the current DHCP lease still owns.
    fn remove_dhcp_lease(&mut self) {
        let Some(lease) = self.dhcp_lease.take() else {
            return;
        };

        if lease.owns_address {
            let wire_address = wire::IpCidr::Ipv4(lease.address);
            self.interface.update_ip_addrs(|addresses| {
                if let Some(index) = addresses.iter().position(|a| *a == wire_address) {
                    addresses.remove(index);
                }
            });
        }

        if lease.owns_route
            && let Some(route) = lease.route()
        {
            self.interface.routes_mut().update(|routes| {
                if let Some(index) = routes
                    .iter()
                    .position(|r| r.cidr == route.cidr && r.via_router == route.via_router)
                {
                    routes.remove(index);
                }
            });
        }

        if !lease.owned_dns_servers.is_empty() {
            for server in &lease.owned_dns_servers {
                let server = wire::IpAddress::Ipv4(*server);
                if let Some(index) = self.dns_servers.iter().position(|s| *s == server) {
                    self.dns_servers.remove(index);
                }
            }
            self.update_socket_dns_servers();
        }

        if !lease.pending {
            log::information!("DHCP lease released, address {}", lease.address.address());
        }
    }

    /// Read the DHCP socket's events and apply them. Returns whether the lease
    /// changed.
    fn poll_dhcp(&mut self) -> bool {
        enum Change {
            Configured(Ipv4Cidr, Option<Ipv4Address>, Vec<Ipv4Address>),
            Deconfigured,
        }

        let Some(handle) = self.dhcp_socket else {
            return false;
        };

        let change = match self.sockets.get_mut::<dhcpv4::Socket>(handle).poll() {
            None if self
                .dhcp_check_limit
                .is_some_and(|limit| crate::get_smoltcp_time(self.time_manager) >= limit) =>
            {
                Change::Deconfigured
            }
            None => return false,
            Some(dhcpv4::Event::Configured(config)) => Change::Configured(
                config.address,
                config.router,
                config.dns_servers.iter().copied().collect(),
            ),
            // The start of the check. The present lease stays.
            Some(dhcpv4::Event::Deconfigured) if self.dhcp_check_limit.is_some() => return false,
            Some(dhcpv4::Event::Deconfigured) => Change::Deconfigured,
        };
        self.dhcp_check_limit = None;

        match change {
            Change::Configured(address, router, dns_servers) => {
                self.apply_dhcp_lease(address, router, dns_servers);
            }
            Change::Deconfigured => self.remove_dhcp_lease(),
        }

        true
    }

    pub(crate) fn get_dhcp_state(&self) -> bool {
        self.dhcp_socket.is_some()
    }

    pub(crate) fn get_ip_addresses_count(&self) -> usize {
        self.interface.ip_addrs().len()
    }

    pub(crate) fn get_ip_address(&self, index: usize) -> Option<IpCidr> {
        self.interface.ip_addrs().get(index).copied()
    }

    pub(crate) fn add_ip_address(&mut self, cidr: IpCidr) -> Result<()> {
        // smoltcp stops the program for a multicast or broadcast address, and
        // for the unspecified IPv6 address. It accepts 0.0.0.0.
        let address = cidr.address();
        if !address.is_unicast() && address != wire::IpAddress::Ipv4(Ipv4Address::UNSPECIFIED) {
            return Err(Kind::InvalidArgument);
        }
        if let Some(lease) = &mut self.dhcp_lease
            && lease.owns_address
            && wire::IpCidr::Ipv4(lease.address) == cidr
        {
            // The address is already installed: it now belongs to the caller.
            lease.owns_address = false;
            return Ok(());
        }

        if self.get_ip_addresses_count() >= IFACE_MAX_ADDR_COUNT {
            return Err(Kind::NoBuffers);
        }

        let mut result = Ok(());

        self.interface.update_ip_addrs(|addrs| {
            result = addrs.push(cidr).map_err(|_| Kind::NoBuffers);
        });

        result
    }

    pub(crate) fn remove_ip_address(&mut self, index: usize) -> Option<IpCidr> {
        let mut cidr = None;

        self.interface.update_ip_addrs(|addrs| {
            if index < addrs.len() {
                cidr = Some(addrs.remove(index));
            }
        });

        if let (Some(removed), Some(lease)) = (&cidr, &mut self.dhcp_lease)
            && lease.owns_address
            && wire::IpCidr::Ipv4(lease.address) == *removed
        {
            lease.owns_address = false;
        }

        cidr
    }

    /// The hardware address. `Unsupported` for an interface without Ethernet
    /// frames, which has none.
    pub(crate) fn require_ethernet_frames(&self) -> Result<smoltcp::wire::EthernetAddress> {
        if !self.ethernet_frames {
            return Err(Kind::Unsupported);
        }
        match self.interface.hardware_addr() {
            smoltcp::wire::HardwareAddress::Ethernet(address) => Ok(address),
            #[allow(unreachable_patterns)]
            _ => Err(Kind::Unsupported),
        }
    }

    /// smoltcp stops the program for a multicast or broadcast address, and on
    /// an interface without Ethernet frames.
    pub(crate) fn set_hardware_address(&mut self, address: &MacAddress) -> Result<()> {
        self.require_ethernet_frames()?;
        let address = smoltcp::wire::EthernetAddress(*address);
        if !address.is_unicast() {
            return Err(Kind::InvalidArgument);
        }
        self.interface
            .set_hardware_addr(smoltcp::wire::HardwareAddress::Ethernet(address));
        Ok(())
    }

    pub(crate) fn get_maximum_transmission_unit(&self) -> usize {
        self.maximum_transmission_unit
    }

    pub(crate) fn get_maximum_burst_size(&self) -> Option<usize> {
        self.maximum_burst_size
    }

    pub(crate) fn add_socket(
        &mut self,
        socket: impl AnySocket<'static>,
    ) -> smoltcp::iface::SocketHandle {
        self.sockets.add(socket)
    }

    /// Release datagram sockets immediately; let TCP dispatch queued data and
    /// FIN/RST before reclaiming its storage. Bound abandoned shutdowns.
    pub(crate) fn retire_socket(
        &mut self,
        handle: SocketHandle,
        #[cfg(feature = "transport_layer_security")] tls_slot: Option<crate::tls::ConnectionSlot>,
    ) {
        let pending_tcp = self.sockets.iter().any(|(h, socket)| {
            h == handle
                && matches!(socket, Socket::Tcp(s) if s.is_open() || s.remote_endpoint().is_some())
        });
        if pending_tcp {
            let deadline =
                crate::get_smoltcp_time(self.time_manager) + smoltcp::time::Duration::from_secs(15);
            self.retired_sockets.push(RetiredSocket {
                handle,
                deadline,
                #[cfg(feature = "transport_layer_security")]
                _tls_slot: tls_slot,
            });
        } else {
            self.sockets.remove(handle);
        }
    }

    pub(crate) fn reap_retired_sockets(&mut self) {
        let now = crate::get_smoltcp_time(self.time_manager);
        self.retired_sockets.retain(|retired| {
            let socket = self
                .sockets
                .get::<smoltcp::socket::tcp::Socket>(retired.handle);
            let finished = (!socket.is_open() && socket.remote_endpoint().is_none())
                || socket.state() == smoltcp::socket::tcp::State::TimeWait;
            if finished || now >= retired.deadline {
                self.sockets.remove(retired.handle);
                false
            } else {
                true
            }
        });
    }

    pub(crate) fn poll(&mut self, device: &mut impl Device) -> (Option<Duration>, bool) {
        let now = crate::get_smoltcp_time(self.time_manager);

        // smoltcp reports no change when it ends a connection without a packet: the time limit
        // expired and the link is down, or the interface lost the address of the connection.
        let connections = active_connections(&self.sockets);
        let mut changed = self.interface.poll(now, device, &mut self.sockets)
            == iface::PollResult::SocketStateChanged
            || active_connections(&self.sockets) != connections;
        changed |= self.poll_dhcp();
        changed |= self.retry_pending_dhcp_lease();
        // After the interface poll, so that a received acknowledgement counts.
        if let Some(limit) = self.handshake_limit {
            limit(self, now);
        }
        self.reap_retired_sockets();

        let poll_at = self.interface.poll_at(now, &self.sockets);

        (
            poll_at.map(|instant| Duration::from_micros((instant - now).total_micros())),
            changed,
        )
    }

    /// Listen again when a handshake does not end in [`HANDSHAKE_LIMIT`]. A
    /// listener has one socket, so an incomplete handshake would refuse each
    /// other client. The runner polls often enough, so this needs no timer.
    ///
    /// The stack follows one handshake at a time. Incomplete handshakes on
    /// several listeners thus get their limits one after the other.
    pub(crate) fn limit_handshake(&mut self, now: smoltcp::time::Instant) {
        let followed = self.handshake.take();
        for (handle, socket) in self.sockets.iter_mut() {
            let Socket::Tcp(socket) = socket else {
                continue;
            };
            // The port is zero for a socket that connects.
            let endpoint = socket.listen_endpoint();
            if followed.is_some_and(|(other, _)| other != handle)
                || socket.state() != tcp::State::SynReceived
                || endpoint.port == 0
            {
                continue;
            }
            let deadline = followed.map_or(now + HANDSHAKE_LIMIT, |(_, deadline)| deadline);
            if now < deadline {
                self.handshake = Some((handle, deadline));
            } else {
                // `listen` clears the connection before the reset of `abort`
                // leaves. It cannot fail on a closed socket with a port.
                socket.abort();
                let _ = socket.listen(endpoint);
            }
            break;
        }
    }

    pub(crate) fn get_next_port(&mut self) -> u16 {
        let port = self.next_local_port;

        self.next_local_port = port.checked_add(1).unwrap_or(MINIMUM_LOCAL_PORT);

        port
    }

    pub(crate) fn get_dns_socket_handle(&mut self) -> SocketHandle {
        match self.dns_socket {
            Some(handle) => handle,
            None => {
                let dns_socket = dns::Socket::new(&self.dns_servers, vec![]);
                let handle = self.sockets.add(dns_socket);
                self.dns_socket = Some(handle);
                handle
            }
        }
    }

    /// Start a query for one record type. Return `UnsupportedQuery` for no type or
    /// for several types, because a query asks for one type only.
    pub(crate) fn start_dns_query(
        &mut self,
        name: &str,
        kind: DnsQueryKind,
    ) -> ResolveResult<dns::QueryHandle> {
        let query_type = match kind {
            DnsQueryKind::A => DnsQueryType::A,
            DnsQueryKind::Aaaa => DnsQueryType::Aaaa,
            DnsQueryKind::Cname => DnsQueryType::Cname,
            DnsQueryKind::Ns => DnsQueryType::Ns,
            DnsQueryKind::Soa => DnsQueryType::Soa,
            _ => return Err(ResolveError::UnsupportedQuery),
        };

        let socket_handle = self.get_dns_socket_handle();
        let query_handle = self
            .sockets
            .get_mut::<dns::Socket>(socket_handle)
            .start_query(self.interface.context(), name, query_type)
            .map_err(crate::error::dns_start_error)?;

        Ok(query_handle)
    }

    /// Free the slot of a query that has no result yet. Panic if it is free.
    pub(crate) fn cancel_dns_query(&mut self, query_handle: dns::QueryHandle) {
        let socket_handle = self.get_dns_socket_handle();
        self.sockets
            .get_mut::<dns::Socket>(socket_handle)
            .cancel_query(query_handle);
    }

    /// Read the result of a query. A ready result also frees its slot.
    pub(crate) fn get_dns_query_result(
        &mut self,
        query_handle: dns::QueryHandle,
        waker: Option<&Waker>,
    ) -> Poll<ResolveResult<Vec<IpAddr>>> {
        let socket_handle = self.get_dns_socket_handle();
        let socket = self.sockets.get_mut::<dns::Socket>(socket_handle);

        match socket.get_query_result(query_handle) {
            // The runner does not poll a disabled interface, so the query
            // would never end.
            Err(dns::GetQueryResultError::Pending) if !self.enabled => {
                socket.cancel_query(query_handle);
                Poll::Ready(Err(ResolveError::NetworkDown))
            }
            Err(dns::GetQueryResultError::Pending) => {
                if let Some(waker) = waker {
                    socket.register_query_waker(query_handle, waker);
                }
                Poll::Pending
            }
            Err(e) => Poll::Ready(Err(crate::error::dns_result_error(e))),
            Ok(query_result) => {
                Poll::Ready(Ok(query_result.iter().copied().map(Into::into).collect()))
            }
        }
    }
}

/// Unknown controllers retain their cached link semantics. A failing controller
/// must not make a disconnected interface eligible for new sockets.
fn controller_link_state(controller: &dyn DirectCharacterDevice, fallback: bool) -> bool {
    use file_system::ControlCommand;
    use shared::AnyByLayout;
    let mut up = 0u8;
    match controller.control_sync(
        crate::IS_LINK_UP::IDENTIFIER,
        AnyByLayout::from(&()),
        AnyByLayout::from_mutable(&mut up),
    ) {
        // The controller wrote the payload; an unknown byte is not a valid flag.
        Ok(()) => bool::try_from(up).unwrap_or(false),
        Err(io_error::Kind::Unsupported) => fallback,
        Err(_) => false,
    }
}

#[cfg(test)]
mod dhcp_tests;

#[cfg(test)]
mod link_tests {
    use super::*;
    use file_system::{ControlCommandIdentifier, DirectBaseOperations, MountOperations};
    use shared::AnyByLayout;
    struct Controller(Option<io_error::Result<bool>>);
    impl MountOperations for Controller {}
    impl DirectCharacterDevice for Controller {}
    impl DirectBaseOperations for Controller {
        fn read(
            &self,
            _: &mut Context<'_>,
            _: &mut [u8],
            _: file_system::Size,
        ) -> Poll<io_error::Result<usize>> {
            Poll::Ready(Err(io_error::Kind::Unsupported))
        }
        fn write(
            &self,
            _: &mut Context<'_>,
            _: &[u8],
            _: file_system::Size,
        ) -> Poll<io_error::Result<usize>> {
            Poll::Ready(Err(io_error::Kind::Unsupported))
        }
        fn control(
            &self,
            _: &mut Context<'_>,
            _: ControlCommandIdentifier,
            _: &AnyByLayout,
            output: &mut AnyByLayout,
        ) -> Poll<io_error::Result<()>> {
            Poll::Ready(match self.0 {
                Some(Ok(value)) => {
                    *output.cast_mutable::<u8>().unwrap() = value as u8;
                    Ok(())
                }
                Some(Err(error)) => Err(error),
                None => Err(io_error::Kind::Unsupported),
            })
        }
    }
    #[test]
    fn availability_requires_administrative_enable_and_effective_link() {
        let clock = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let (mut packets, _) = crate::create_loopback_device();
        let mut stack = StackInner::new(
            "wifi",
            &mut packets,
            Controller(Some(Ok(false))),
            1,
            smoltcp::time::Instant::from_millis(0),
            clock,
        );
        assert!(stack.is_up); // the old cached default must not override disassociation
        assert!(!stack.is_available());
        stack.controller = Box::new(Controller(Some(Ok(true))));
        assert!(stack.is_available());
        stack.set_state(false);
        assert!(!stack.is_available());
    }

    #[test]
    fn effective_link_uses_controller_and_only_falls_back_when_unsupported() {
        assert!(!controller_link_state(&Controller(Some(Ok(false))), true));
        assert!(controller_link_state(&Controller(Some(Ok(true))), false));
        assert!(controller_link_state(&Controller(None), true));
        assert!(!controller_link_state(&Controller(None), false));
        assert!(!controller_link_state(
            &Controller(Some(Err(io_error::Kind::ResourceBusy))),
            true
        ));
        assert!(!controller_link_state(
            &Controller(Some(Err(io_error::Kind::InputOutput))),
            true
        ));
    }
}
