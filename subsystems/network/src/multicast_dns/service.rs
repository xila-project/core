//! The multicast DNS responder task.
//!
//! The task waits for an interface address, joins the multicast groups,
//! probes for the host name, announces it and then answers queries. See the
//! [module documentation](super) for the behaviour that RFC 6762 asks for and
//! the parts that this responder leaves out.

use alloc::{boxed::Box, format, string::String};
use core::{
    future::{Future, poll_fn},
    pin::Pin,
    task::Poll,
    time::Duration,
};

use embassy_futures::select::{Either, select};
use embassy_time::{Instant, Timer};
use smoltcp::{
    socket::udp,
    wire::{IpAddress, IpCidr, IpEndpoint},
};
use task::{Manager as TaskManager, TaskIdentifier};

use super::{
    HOP_LIMIT, IPV4_GROUP, IPV6_GROUP, PORT,
    configuration::{self, Configuration, MAXIMUM_HOST_NAME_LENGTH},
    groups,
    message::{self, Addresses, Event, Name, Question},
};
use crate::{Manager, Port, UdpSocket};
use io_error::Result;

cfg_select! {
    feature = "multicast_dns_services" => {
        use super::message::services::{Announcement, MAXIMUM_SERVICE_MESSAGE_SIZE, Services};
    }
    _ => {
        /// No service, without the `multicast_dns_services` feature.
        #[derive(Clone, Copy, Default)]
        struct Services {}

        impl Services {
            fn message_size(&self, _: usize) -> usize {
                message::MAXIMUM_MESSAGE_SIZE
            }
        }
    }
}

/// The receive buffer: three messages of up to this size in total. A larger
/// message is dropped, also the answer of a host that defends its name.
const RECEIVE_PAYLOAD_SIZE: usize = if cfg!(feature = "multicast_dns_services") {
    1232
} else {
    768
};
const RECEIVE_PACKET_COUNT: usize = 3;

/// Room for one message to each multicast group.
const TRANSMIT_PACKET_COUNT: usize = 2;

/// The bytes that a name conflict adds to the host name label.
const SUFFIX_LENGTH: usize = 5;

/// Discard queued datagrams if the stack cannot transmit them in this time.
const TRANSMIT_TIMEOUT: embassy_time::Duration = embassy_time::Duration::from_secs(2);

/// The number of probes, and the time between them (RFC 6762 section 8.1).
const PROBE_COUNT: usize = 3;
const PROBE_INTERVAL: Duration = Duration::from_millis(250);

/// The largest random delay before the first probe.
const FIRST_PROBE_DELAY: Duration = Duration::from_millis(250);

/// The number of announcements, and the time between them (RFC 6762
/// section 8.3).
const ANNOUNCEMENT_COUNT: usize = 2;
const ANNOUNCEMENT_INTERVAL: Duration = Duration::from_secs(1);

/// The time between two checks of the addresses of the interface.
const ADDRESS_CHECK_INTERVAL: Duration = Duration::from_secs(10);

/// A unicast question gets a multicast answer for a record that was not
/// multicast within a quarter of its time to live (RFC 6762 section 5.4).
const REFRESH_INTERVAL: Duration = Duration::from_secs(message::TIME_TO_LIVE as u64 / 4);

/// A record is not sent to the group again within this time (RFC 6762
/// section 6).
const MINIMUM_MULTICAST_INTERVAL: Duration = Duration::from_secs(1);
const MINIMUM_PROBE_RESPONSE_INTERVAL: Duration = Duration::from_millis(250);

/// The most unicast answers in one second: the source address can be false.
const MAXIMUM_UNICAST_ANSWERS: u8 = 10;

/// The time between two checks for an interface address at startup.
const NETWORK_POLL_INTERVAL: Duration = Duration::from_secs(10);

/// After this many name conflicts, each new attempt waits `CONFLICT_DELAY`
/// (RFC 6762 section 8.1 asks for a delay after 15 conflicts in 10 seconds).
const CONFLICT_LIMIT: u32 = 15;
const CONFLICT_DELAY: Duration = Duration::from_secs(5);

/// The multicast DNS service, assembled from the runtime subsystems it needs.
pub struct Service {
    task_manager: &'static TaskManager,
    network: &'static Manager,
    time: &'static time::Manager<'static>,
    virtual_file_system: &'static virtual_file_system::VirtualFileSystem,
    services: Services,
}

impl Service {
    pub fn new(
        task_manager: &'static TaskManager,
        network: &'static Manager,
        time: &'static time::Manager<'static>,
        virtual_file_system: &'static virtual_file_system::VirtualFileSystem,
    ) -> Self {
        Self {
            task_manager,
            network,
            time,
            virtual_file_system,
            services: Services::default(),
        }
    }

    /// Announce the network services of the board with DNS-SD (RFC 6763).
    /// Return `InvalidArgument` for an invalid service type, port or text, for
    /// two services of one type, and for records that do not fit one message.
    #[cfg(feature = "multicast_dns_services")]
    pub fn with_announcements(self, announcements: &'static [Announcement]) -> Result<Self> {
        // Another board with the same list must be able to read each message.
        const { assert!(MAXIMUM_SERVICE_MESSAGE_SIZE <= RECEIVE_PAYLOAD_SIZE) };
        let services = Services::new(announcements).ok_or(io_error::Kind::InvalidArgument)?;
        Ok(Self { services, ..self })
    }

    /// Read the configuration and, unless it switches the responder off, spawn
    /// the service task. Return the identifier of the task, or `None` when the
    /// configuration disables the responder.
    pub async fn start(self, task: TaskIdentifier) -> Result<Option<TaskIdentifier>> {
        self.start_on(task, None).await
    }

    /// Start the service on a selected executor. With no selection, use the
    /// executor that calls this method.
    pub async fn start_on(
        self,
        task: TaskIdentifier,
        executor: Option<task::SpawnerIdentifier>,
    ) -> Result<Option<TaskIdentifier>> {
        let Configuration { enabled, host_name } =
            configuration::load(self.virtual_file_system, task).await;
        if !enabled {
            log::information!("multicast DNS: switched off by the configuration");
            return Ok(None);
        }
        let network = self.network;
        let time = self.time;
        let services = self.services;
        let service = move |_| async move {
            run(network, time, host_name, services).await;
        };
        let name = "Multicast DNS responder";
        match executor {
            Some(executor) => self
                .task_manager
                .spawn_on_executor(task, name, executor, service),
            None => self.task_manager.spawn(task, name, None, service).await,
        }
        .map(|(_, identifier)| Some(identifier))
        .map_err(io_error::Kind::from)
    }
}

/// The host name label: the configured one, or `xila-` and six hexadecimal
/// digits, with `-` and four more after a conflict.
fn choose_label(base: &str, suffix: Option<u16>) -> String {
    match suffix {
        None => String::from(base),
        Some(suffix) => {
            // The base is ASCII: it is validated, or it is generated.
            let length = base.len().min(MAXIMUM_HOST_NAME_LENGTH - SUFFIX_LENGTH);
            format!("{}-{suffix:04x}", &base[..length])
        }
    }
}

/// The default host name label: `xila-` and the last three bytes of the
/// hardware address, or three random bytes when the interface has none.
fn default_base(hardware_address: Option<[u8; 6]>, random: u32) -> String {
    match hardware_address {
        Some(address) => format!(
            "xila-{:02x}{:02x}{:02x}",
            address[3], address[4], address[5]
        ),
        None => format!("xila-{:06x}", random & 0x00FF_FFFF),
    }
}

/// The records that have their own multicast time: the IPv4 addresses, the
/// IPv6 addresses, the list of the service types and each service.
const RECORD_COUNT: usize = cfg_select! {
    feature = "multicast_dns_services" => { 3 + message::services::MAXIMUM_SERVICES }
    _ => { 2 }
};

/// The monotonic time of the last multicast of each record to each group, IPv4
/// first, in milliseconds that wrap after 49 days.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MulticastTimes([[u32; RECORD_COUNT]; 2]);

impl MulticastTimes {
    /// No record has a multicast within the last 24 days.
    fn new(now: Duration) -> Self {
        let long_ago = (now.as_millis() as u32).wrapping_sub(1 << 31);
        Self([[long_ago; RECORD_COUNT]; 2])
    }

    /// Remove from `question` the records that were multicast to the group of
    /// `peer` less than `interval` ago.
    fn hold_back(
        &self,
        peer: IpAddress,
        now: Duration,
        interval: Duration,
        question: &mut Question,
    ) {
        let times = &self.0[usize::from(matches!(peer, IpAddress::Ipv6(_)))];
        let recent = |record: usize| {
            (now.as_millis() as u32).wrapping_sub(times[record]) < interval.as_millis() as u32
        };
        question.known_ipv4 |= recent(0);
        question.known_ipv6 |= recent(1);
        #[cfg(feature = "multicast_dns_services")]
        question.services.retain(|record| !recent(2 + record));
    }

    /// Store the time of the records in the answer to `question`.
    fn record(
        &mut self,
        peer: IpAddress,
        now: Duration,
        question: &Question,
        addresses: &Addresses,
    ) {
        let times = &mut self.0[usize::from(matches!(peer, IpAddress::Ipv6(_)))];
        let now = now.as_millis() as u32;
        #[cfg(feature = "multicast_dns_services")]
        let has_services = {
            let mut has_services = false;
            question.services.for_each(|record| {
                times[2 + record] = now;
                has_services |= record != 0;
            });
            has_services
        };
        #[cfg(not(feature = "multicast_dns_services"))]
        let has_services = false;
        // An answer has the addresses of both families, unless it only lists
        // the service types.
        let has_addresses = question.wants_ipv4 || question.wants_ipv6 || has_services;
        for (record, known, wanted, has) in [
            (
                0,
                question.known_ipv4,
                question.wants_ipv4,
                addresses.first_ipv4().is_some(),
            ),
            (
                1,
                question.known_ipv6,
                question.wants_ipv6,
                addresses.first_ipv6().is_some(),
            ),
        ] {
            if !known && (wanted || (has && has_addresses)) {
                times[record] = now;
            }
        }
    }

    /// Store the time of an announcement. It has each record but number 2, the
    /// list of the service types.
    fn record_announcement(&mut self, peer: IpAddress, now: Duration) {
        let times = &mut self.0[usize::from(matches!(peer, IpAddress::Ipv6(_)))];
        for (record, time) in times.iter_mut().enumerate() {
            if record != 2 {
                *time = now.as_millis() as u32;
            }
        }
    }
}

/// The state of the responder between two messages.
struct Responder {
    network: &'static Manager,
    time: &'static time::Manager<'static>,
    socket: UdpSocket,
    label: String,
    addresses: Addresses,
    #[cfg_attr(not(feature = "multicast_dns_services"), allow(dead_code))]
    services: Services,
    multicast_times: MulticastTimes,
    /// The start of the present second, and its number of unicast answers.
    unicast_answers: (Duration, u8),
    /// A unicast answer was queued after the last multicast message.
    unicast_queued: bool,
    transmit_deadline: Option<Instant>,
    /// The message that is being built, allocated once.
    scratch: Box<[u8]>,
}

/// What ended a session.
#[derive(Debug, PartialEq, Eq)]
enum SessionEnd {
    /// Probe with the same name after a link change or a conflict with a claimed name.
    Restart,
    /// Another host claims the name while this host probes for it.
    NameConflict,
}

impl SessionEnd {
    fn conflict(probing: bool) -> Self {
        if probing {
            Self::NameConflict
        } else {
            Self::Restart
        }
    }
}

async fn run(
    network: &'static Manager,
    time: &'static time::Manager<'static>,
    configured: Option<String>,
    services: Services,
) {
    // `default_base` returns 11 bytes.
    let length = configured.as_ref().map_or(11, String::len) + SUFFIX_LENGTH;
    let message_size = services.message_size(length.min(MAXIMUM_HOST_NAME_LENGTH));
    let socket = loop {
        while !network.has_ip_address(None).await {
            task::sleep(NETWORK_POLL_INTERVAL).await;
        }
        match open_socket(network, message_size).await {
            Ok(socket) => break socket,
            Err(error) => {
                log::warning!("multicast DNS: cannot open the socket ({error}); retrying");
                task::sleep(NETWORK_POLL_INTERVAL).await;
            }
        }
    };

    let base = match configured {
        Some(name) => name,
        None => default_base(
            socket.interface_hardware_address().await,
            network.random_u32().unwrap_or(0),
        ),
    };
    let mut responder = Responder {
        network,
        time,
        socket,
        label: choose_label(&base, None),
        addresses: Addresses::new(),
        services,
        multicast_times: MulticastTimes::new(time.monotonic_now()),
        unicast_answers: (Duration::ZERO, 0),
        unicast_queued: false,
        transmit_deadline: None,
        scratch: alloc::vec![0u8; message_size].into_boxed_slice(),
    };

    let mut conflicts = 0u32;
    loop {
        responder.addresses = responder.socket.interface_addresses().await;
        if !join_groups(&responder.socket, &responder.addresses).await {
            task::sleep(NETWORK_POLL_INTERVAL).await;
            continue;
        }
        let reason = responder.session().await;
        // A conflict or interface change invalidates queued messages.
        responder.socket.with_mutable(reset_binding).await;
        if reason == SessionEnd::NameConflict {
            log::warning!(
                "multicast DNS: another host uses {}.local; choosing a new name",
                responder.label
            );
            conflicts = conflicts.saturating_add(1);
            let suffix = network.random_u32().unwrap_or(conflicts) as u16;
            responder.label = choose_label(&base, Some(suffix));
            if conflicts >= CONFLICT_LIMIT {
                task::sleep(CONFLICT_DELAY).await;
            }
        }
    }
}

async fn open_socket(network: &'static Manager, message_size: usize) -> Result<UdpSocket> {
    let mut socket = network
        .new_udp_socket(
            TRANSMIT_PACKET_COUNT * message_size,
            RECEIVE_PAYLOAD_SIZE,
            RECEIVE_PACKET_COUNT,
            TRANSMIT_PACKET_COUNT,
            None,
        )
        .await?;
    if let Err(error) = socket.bind(Port::from_inner(PORT)).await {
        socket.close().await;
        return Err(error);
    }
    socket.set_hop_limit(Some(HOP_LIMIT)).await;
    Ok(socket)
}

async fn join_groups(socket: &UdpSocket, addresses: &Addresses) -> bool {
    let mut joined = false;
    for (group, _) in groups(addresses) {
        match socket.join_multicast_group(group.into()).await {
            Ok(()) => joined = true,
            Err(error) => {
                log::warning!("multicast DNS: cannot join the group {group} ({error})");
            }
        }
    }
    joined
}

impl Responder {
    /// Probe for the name, announce it and answer queries until a conflict or
    /// a change to the interface.
    async fn session(&mut self) -> SessionEnd {
        task::sleep(self.network.random_up_to(FIRST_PROBE_DELAY)).await;
        // Drop datagrams from before the first probe as well as sends from the
        // previous session.
        self.socket.with_mutable(reset_binding).await;
        self.unicast_queued = false;
        self.transmit_deadline = None;

        for _ in 0..PROBE_COUNT {
            if !self.send_to_groups(false).await {
                return SessionEnd::Restart;
            }
            if let Some(reason) = self.listen(PROBE_INTERVAL, true).await {
                return reason;
            }
        }
        for _ in 0..ANNOUNCEMENT_COUNT {
            if !self.send_to_groups(true).await {
                return SessionEnd::Restart;
            }
            if let Some(reason) = self.listen(ANNOUNCEMENT_INTERVAL, false).await {
                return reason;
            }
        }
        log::information!("multicast DNS: {}.local", self.label);
        loop {
            if let Some(reason) = self.listen(ADDRESS_CHECK_INTERVAL, false).await {
                return reason;
            }
        }
    }

    /// Receive messages for `duration` or until the session ends.
    async fn listen(&mut self, duration: Duration, probing: bool) -> Option<SessionEnd> {
        match select(self.receive(probing), task::sleep(duration)).await {
            Either::First(reason) => Some(reason),
            Either::Second(()) => None,
        }
    }

    /// Handle received messages. Monitor the transmit queue even with no
    /// incoming traffic.
    async fn receive(&mut self, probing: bool) -> SessionEnd {
        let name = Name::new(&self.label);
        let addresses = self.addresses;
        #[cfg(feature = "multicast_dns_services")]
        let services = self.services;
        let time = self.time;
        let scratch = &mut self.scratch;
        let multicast_times = &mut self.multicast_times;
        let unicast_answers = &mut self.unicast_answers;
        let unicast_queued = &mut self.unicast_queued;
        let transmit_deadline = &mut self.transmit_deadline;
        poll_fn(|context| {
            self.socket
                .poll_with_interface(context, |socket, subnets, context| {
                    expire_transmit_queue(socket, transmit_deadline, Instant::now());
                    if Addresses::from(subnets) != addresses {
                        return Poll::Ready(SessionEnd::Restart);
                    }
                    loop {
                        let (data, source) = match socket.recv() {
                            Ok(received) => received,
                            Err(udp::RecvError::Exhausted) => break,
                            Err(udp::RecvError::Truncated) => continue,
                        };
                        let Some(route) = ReplyRoute::new(source, subnets, &addresses) else {
                            continue;
                        };
                        let event = message::read(data, &name, &addresses, probing);
                        #[cfg(feature = "multicast_dns_services")]
                        let event = services.read(data, &name, probing, event).unwrap_or(event);
                        let legacy = source.endpoint.port != PORT;
                        match event {
                            // Only port 5353 can carry a multicast DNS response.
                            Event::Conflict if !legacy => {
                                return Poll::Ready(SessionEnd::conflict(probing));
                            }
                            Event::Question(question)
                                if !probing && (!legacy || route.unicast_source.is_some()) =>
                            {
                                let write = |scratch: &mut [u8], question: &Question| {
                                    cfg_select! {
                                        feature = "multicast_dns_services" => {
                                            services.write_answer(
                                                scratch, &name, &addresses, question, legacy,
                                            )
                                        }
                                        _ => {
                                            message::write_answer(
                                                scratch, &name, &addresses, question, legacy,
                                            )
                                        }
                                    }
                                };
                                let peer = route.peer.addr;
                                let now = time.monotonic_now();
                                let mut question = question;
                                let (mut destination, mut local_address) =
                                    route.destination(legacy || question.unicast);
                                // RFC 6762 section 5.4: refresh the caches of
                                // the other hosts.
                                if destination != route.group && !legacy && !route.direct {
                                    let mut stale = question;
                                    multicast_times.hold_back(
                                        peer,
                                        now,
                                        REFRESH_INTERVAL,
                                        &mut stale,
                                    );
                                    // The host that probes decides after 750 ms,
                                    // so its answer must not wait behind another
                                    // unicast answer.
                                    let is_blocked = *unicast_queued && socket.send_queue() != 0;
                                    if (question.probe && is_blocked)
                                        || write(scratch, &stale).is_some_and(|length| length != 0)
                                    {
                                        (destination, local_address) = route.destination(false);
                                    }
                                }
                                let multicast = destination == route.group;
                                if multicast {
                                    let interval = if question.probe {
                                        MINIMUM_PROBE_RESPONSE_INTERVAL
                                    } else {
                                        MINIMUM_MULTICAST_INTERVAL
                                    };
                                    multicast_times.hold_back(peer, now, interval, &mut question);
                                } else if !unicast_allowed(unicast_answers, now) {
                                    continue;
                                }
                                let Some(length) = write(scratch, &question) else {
                                    continue;
                                };
                                if length == 0 {
                                    continue;
                                }
                                if multicast {
                                    drop_unicast_answers(socket, unicast_queued, transmit_deadline);
                                }
                                let message = &scratch[..length];
                                if send(socket, message, destination, local_address).is_ok() {
                                    if multicast {
                                        multicast_times.record(peer, now, &question, &addresses);
                                    } else {
                                        *unicast_queued = true;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Some(deadline) =
                        expire_transmit_queue(socket, transmit_deadline, Instant::now())
                    {
                        // The deadline check above handles expiry. Poll the timer
                        // to register a wake even if neighbour discovery makes no progress.
                        let _ = Pin::new(&mut Timer::at(deadline)).poll(context);
                        socket.register_send_waker(context.waker());
                    }
                    socket.register_recv_waker(context.waker());
                    Poll::Pending
                })
        })
        .await
    }

    /// Send a probe or announcement to the configured multicast groups.
    /// Return false if the interface changed before the message was queued.
    async fn send_to_groups(&mut self, announcement: bool) -> bool {
        let name = Name::new(&self.label);
        let addresses = self.addresses;
        let scratch = &mut self.scratch;
        let length = cfg_select! {
            feature = "multicast_dns_services" => {
                if announcement {
                    self.services.write_announcement(scratch, &name, &addresses)
                } else {
                    self.services.write_probe(scratch, &name, &addresses)
                }
            }
            _ => {
                if announcement {
                    message::write_announcement(scratch, &name, &addresses)
                } else {
                    message::write_probe(scratch, &name, &addresses)
                }
            }
        }
        .expect("the scratch buffer fits every message");
        let scratch = &self.scratch[..length];
        let time = self.time;
        let multicast_times = &mut self.multicast_times;
        let unicast_queued = &mut self.unicast_queued;
        let transmit_deadline = &mut self.transmit_deadline;
        poll_fn(|context| {
            self.socket
                .poll_with_interface(context, |socket, subnets, _| {
                    if Addresses::from(subnets) != addresses {
                        return Poll::Ready(false);
                    }
                    drop_unicast_answers(socket, unicast_queued, transmit_deadline);
                    for (group, source) in groups(&addresses) {
                        if send(socket, scratch, IpEndpoint::new(group, PORT), source).is_ok()
                            && announcement
                        {
                            multicast_times.record_announcement(group, time.monotonic_now());
                        }
                    }
                    Poll::Ready(true)
                })
        })
        .await
    }
}

fn reset_binding(socket: &mut udp::Socket<'_>) {
    socket.close();
    socket
        .bind(PORT)
        .expect("a closed socket can bind to the multicast DNS port");
}

/// Make room for a multicast message. A unicast answer can wait for the
/// hardware address of a host that never answers. It is at the head of the only
/// queue, so each message behind it would wait with it until the deadline
/// discards all of them. A querier repeats its question, so discard the queue.
/// This also discards the datagrams that wait in the receive buffer, which is
/// cheaper than a second socket for the unicast answers.
fn drop_unicast_answers(
    socket: &mut udp::Socket<'_>,
    queued: &mut bool,
    deadline: &mut Option<Instant>,
) {
    if core::mem::take(queued) && socket.send_queue() != 0 {
        reset_binding(socket);
        *deadline = None;
    }
}

/// Keep the same deadline until the queue drains. Closing and rebinding the
/// socket drops a datagram even if smoltcp is still waiting for its neighbour.
fn expire_transmit_queue(
    socket: &mut udp::Socket<'_>,
    deadline: &mut Option<Instant>,
    now: Instant,
) -> Option<Instant> {
    if socket.send_queue() == 0 {
        *deadline = None;
    } else if now >= *deadline.get_or_insert(now + TRANSMIT_TIMEOUT) {
        reset_binding(socket);
        *deadline = None;
    }
    *deadline
}

/// Count a unicast answer. Return whether the responder can send it.
fn unicast_allowed((start, count): &mut (Duration, u8), now: Duration) -> bool {
    if now.saturating_sub(*start) >= Duration::from_secs(1) {
        (*start, *count) = (now, 0);
    }
    let is_allowed = *count < MAXIMUM_UNICAST_ANSWERS;
    *count += u8::from(is_allowed);
    is_allowed
}

fn group_endpoint(peer: IpAddress) -> IpEndpoint {
    let group = match peer {
        IpAddress::Ipv4(_) => IpAddress::from(IPV4_GROUP),
        IpAddress::Ipv6(_) => IpAddress::from(IPV6_GROUP),
    };
    IpEndpoint::new(group, PORT)
}

fn local_address(addresses: &Addresses, peer: IpAddress) -> Option<IpAddress> {
    match peer {
        IpAddress::Ipv4(_) => addresses.first_ipv4().map(IpAddress::Ipv4),
        IpAddress::Ipv6(_) => addresses.first_ipv6().map(IpAddress::Ipv6),
    }
}

/// The local addresses available to answer a packet. Unicast packets must
/// come from a local subnet. A multicast query from another subnet can still
/// receive a multicast answer.
struct ReplyRoute {
    peer: IpEndpoint,
    group: IpEndpoint,
    direct: bool,
    multicast_source: IpAddress,
    unicast_source: Option<IpAddress>,
}

impl ReplyRoute {
    fn new(metadata: udp::UdpMetadata, subnets: &[IpCidr], addresses: &Addresses) -> Option<Self> {
        let peer = metadata.endpoint;
        let group = group_endpoint(peer.addr);
        let destination = metadata.local_address?;
        let multicast_source = local_address(addresses, peer.addr)?;
        let unicast_source = subnets.iter().find_map(|subnet| {
            if !subnet.contains_addr(&peer.addr)
                || !subnet.address().is_unicast()
                || !peer.addr.is_unicast()
                || matches!((subnet, peer.addr), (IpCidr::Ipv4(subnet), IpAddress::Ipv4(peer))
                    if subnet.broadcast() == Some(peer))
            {
                return None;
            }
            Some(subnet.address())
        });
        let direct = destination != group.addr;
        if direct && (unicast_source.is_none() || !addresses.contains(destination.into())) {
            return None;
        }
        Some(Self {
            peer,
            group,
            direct,
            multicast_source,
            unicast_source,
        })
    }

    fn destination(&self, unicast_requested: bool) -> (IpEndpoint, IpAddress) {
        if (unicast_requested || self.direct)
            && let Some(source) = self.unicast_source
        {
            (self.peer, source)
        } else {
            (self.group, self.multicast_source)
        }
    }
}

/// Queue a message with an explicit local source address.
fn send(
    socket: &mut udp::Socket<'_>,
    data: &[u8],
    destination: IpEndpoint,
    source: IpAddress,
) -> core::result::Result<(), udp::SendError> {
    let mut metadata = udp::UdpMetadata::from(destination);
    metadata.local_address = Some(source);
    socket.send_slice(data, metadata)
}

#[cfg(test)]
mod interface_tests;

#[cfg(test)]
mod tests {
    use super::{message::MAXIMUM_MESSAGE_SIZE, *};
    use crate::{UdpMetadata, sntp::support::host_time_manager, tests::initialize};
    use alloc::vec::Vec;
    use core::net::Ipv4Addr;
    use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
    use smoltcp::phy::PacketMeta;

    /// The tests share the port of multicast DNS on the loopback interface.
    static TEST_MUTEX: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());

    /// A query for `name`.local from a socket that is not bound to port 5353.
    fn query(name: &str, question_type: u8) -> Vec<u8> {
        let mut packet = alloc::vec![0xAB, 0xCD, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        packet.push(name.len() as u8);
        packet.extend_from_slice(name.as_bytes());
        packet.extend_from_slice(&[5, b'l', b'o', b'c', b'a', b'l', 0, 0, question_type, 0, 1]);
        packet
    }

    fn group() -> UdpMetadata {
        UdpMetadata::new(
            crate::IpAddress::from([224, 0, 0, 251]),
            Port::from_inner(PORT),
            None,
            PacketMeta::default(),
        )
    }

    #[task::test]
    async fn a_host_answers_a_legacy_query_about_its_name_once_it_owns_it() {
        let _guard = TEST_MUTEX.lock().await;
        let network = initialize().await;
        let time = host_time_manager();
        let mut querier = network.new_udp_socket(512, 512, 4, 4, None).await.unwrap();
        querier.bind_ephemeral().await.unwrap();

        let asking = async {
            // The responder ignores queries until its probes and its first
            // announcement are out, so the query is repeated.
            for _ in 0..40 {
                querier
                    .write_to(&query("Test-Host", 1), &group())
                    .await
                    .unwrap();
                let mut buffer = [0u8; 512];
                let received = select(
                    querier.read_from(&mut buffer),
                    task::sleep(Duration::from_millis(250)),
                )
                .await;
                if let Either::First(Ok((length, _))) = received {
                    return buffer[..length].to_vec();
                }
            }
            panic!("no answer");
        };
        let host_name = Some(String::from("test-host"));
        let responder = run(network, time, host_name, Services::default());
        let answer = match select(responder, asking).await {
            Either::Second(answer) => answer,
            Either::First(()) => unreachable!("the responder never stops"),
        };
        querier.close().await;

        assert_eq!(&answer[0..2], [0xAB, 0xCD], "the identifier is repeated");
        assert_eq!(answer[2] & 0x80, 0x80, "a response");
        assert_eq!(answer[3] & 0x0F, 0, "no error");
        assert_eq!(&answer[4..6], [0, 1], "the question is repeated");
        assert_eq!(&answer[6..8], [0, 2], "both loopback addresses");
        // The first record after the question: name pointer, A, IN, TTL 10.
        let record = 12 + 1 + 9 + 1 + 5 + 1 + 4;
        assert_eq!(&answer[record..record + 4], [0xC0, 12, 0, 1]);
        assert_eq!(&answer[record + 4..record + 6], [0, 1]);
        assert_eq!(&answer[record + 6..record + 10], [0, 0, 0, 10]);
        assert_eq!(&answer[record + 12..record + 16], [127, 0, 0, 1]);
    }

    async fn test_responder(network: &'static Manager) -> Responder {
        let socket = open_socket(network, MAXIMUM_MESSAGE_SIZE).await.unwrap();
        let addresses = socket.interface_addresses().await;
        assert!(join_groups(&socket, &addresses).await);
        Responder {
            network,
            time: host_time_manager(),
            socket,
            label: String::from("conflict-host"),
            addresses,
            services: Services::default(),
            multicast_times: MulticastTimes::new(Duration::ZERO),
            unicast_answers: (Duration::ZERO, 0),
            unicast_queued: false,
            transmit_deadline: None,
            scratch: alloc::vec![0u8; MAXIMUM_MESSAGE_SIZE].into_boxed_slice(),
        }
    }

    #[task::test]
    async fn a_conflict_with_a_claimed_name_restarts_probing_before_renaming() {
        let _guard = TEST_MUTEX.lock().await;
        let network = initialize().await;
        let mut responder = test_responder(network).await;

        let mut other = Addresses::new();
        other.push(Ipv4Addr::new(192, 0, 2, 99).into());
        let mut buffer = [0u8; MAXIMUM_MESSAGE_SIZE];
        let length =
            message::write_announcement(&mut buffer, &Name::new("conflict-host"), &other).unwrap();
        let mut other_socket = network.new_udp_socket(512, 512, 4, 4, None).await.unwrap();

        other_socket.bind_ephemeral().await.unwrap();
        other_socket
            .write_to(&buffer[..length], &group())
            .await
            .unwrap();
        assert_eq!(
            responder.listen(Duration::from_millis(100), false).await,
            None
        );

        other_socket.with_mutable(reset_binding).await;
        other_socket
            .write_to(&buffer[..length], &group())
            .await
            .unwrap();
        assert_eq!(
            responder.listen(Duration::from_secs(1), false).await,
            Some(SessionEnd::Restart)
        );
        assert_eq!(responder.label, "conflict-host");

        other_socket
            .write_to(&buffer[..length], &group())
            .await
            .unwrap();
        assert_eq!(
            responder.listen(Duration::from_secs(1), true).await,
            Some(SessionEnd::NameConflict)
        );
        responder.socket.close().await;
        other_socket.close().await;
    }

    #[task::test]
    async fn an_address_change_restarts_the_session_before_an_announcement() {
        let _guard = TEST_MUTEX.lock().await;
        let mut responder = test_responder(initialize().await).await;

        // The socket has acquired addresses since the responder last read them.
        responder.addresses = Addresses::new();
        assert_eq!(
            responder.listen(Duration::from_secs(1), false).await,
            Some(SessionEnd::Restart)
        );
        let never = responder.multicast_times;
        assert!(!responder.send_to_groups(true).await);
        assert_eq!(responder.multicast_times, never);

        responder.addresses = responder.socket.interface_addresses().await;
        assert!(responder.send_to_groups(false).await);
        assert_eq!(
            responder.multicast_times, never,
            "a probe is not an announcement"
        );
        responder.socket.close().await;
    }

    const TRANSMIT_PAYLOAD_SIZE: usize = TRANSMIT_PACKET_COUNT * MAXIMUM_MESSAGE_SIZE;
    const INTERFACE_IPV4: IpAddress = IpAddress::v4(192, 0, 2, 1);
    const ON_LINK_IPV4: IpAddress = IpAddress::v4(192, 0, 2, 2);

    fn ipv4_subnets() -> [IpCidr; 1] {
        [IpCidr::new(INTERFACE_IPV4, 24)]
    }

    fn incoming(peer: IpAddress, destination: IpAddress) -> udp::UdpMetadata {
        udp::UdpMetadata {
            local_address: Some(destination),
            ..udp::UdpMetadata::from(IpEndpoint::new(peer, PORT))
        }
    }

    #[test]
    fn only_a_local_peer_can_receive_a_unicast_reply() {
        let subnets = ipv4_subnets();
        let addresses = Addresses::from(subnets.as_slice());
        let group = IpAddress::from(IPV4_GROUP);
        let off_link = IpAddress::v4(198, 51, 100, 2);

        let on_link =
            ReplyRoute::new(incoming(ON_LINK_IPV4, INTERFACE_IPV4), &subnets, &addresses).unwrap();
        assert_eq!(
            on_link.destination(false),
            (IpEndpoint::new(ON_LINK_IPV4, PORT), INTERFACE_IPV4)
        );

        let multicast = ReplyRoute::new(incoming(off_link, group), &subnets, &addresses).unwrap();
        assert_eq!(
            multicast.destination(true),
            (IpEndpoint::new(group, PORT), INTERFACE_IPV4)
        );

        assert!(
            ReplyRoute::new(incoming(off_link, INTERFACE_IPV4), &subnets, &addresses).is_none()
        );
    }

    #[test]
    fn an_ipv4_only_interface_cannot_reply_over_ipv6() {
        let subnets = ipv4_subnets();
        let addresses = Addresses::from(subnets.as_slice());
        let peer = IpAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 2);
        let packet = incoming(peer, IPV6_GROUP.into());

        assert!(ReplyRoute::new(packet, &subnets, &addresses).is_none());
        assert_eq!(groups(&addresses).count(), 1);
    }

    #[test]
    fn a_local_reply_that_cannot_be_dispatched_expires() {
        let subnets = ipv4_subnets();
        let addresses = Addresses::from(subnets.as_slice());
        let route = ReplyRoute::new(
            incoming(ON_LINK_IPV4, IPV4_GROUP.into()),
            &subnets,
            &addresses,
        )
        .unwrap();
        let (destination, source) = route.destination(true);

        let mut receive_packets = [udp::PacketMetadata::EMPTY; 1];
        let mut transmit_packets = [udp::PacketMetadata::EMPTY; TRANSMIT_PACKET_COUNT];
        let mut receive_payload = [0; 1];
        let mut transmit_payload = [0; TRANSMIT_PAYLOAD_SIZE];
        let mut socket = udp::Socket::new(
            udp::PacketBuffer::new(&mut receive_packets[..], &mut receive_payload[..]),
            udp::PacketBuffer::new(&mut transmit_packets[..], &mut transmit_payload[..]),
        );
        socket.bind(PORT).unwrap();
        socket.set_hop_limit(Some(HOP_LIMIT));
        send(&mut socket, &[0; MAXIMUM_MESSAGE_SIZE], destination, source).unwrap();

        // Simulate a datagram that remains queued while the neighbour is unresolved.
        let now = Instant::from_secs(10);
        let mut deadline = None;
        assert_eq!(
            expire_transmit_queue(&mut socket, &mut deadline, now),
            Some(now + TRANSMIT_TIMEOUT)
        );
        assert!(
            expire_transmit_queue(
                &mut socket,
                &mut deadline,
                now + embassy_time::Duration::from_secs(1)
            )
            .is_some()
        );
        assert_eq!(socket.send_queue(), MAXIMUM_MESSAGE_SIZE);
        assert_eq!(
            expire_transmit_queue(&mut socket, &mut deadline, now + TRANSMIT_TIMEOUT),
            None
        );
        assert_eq!(socket.send_queue(), 0);
        assert_eq!(socket.endpoint().port, PORT);
        assert_eq!(socket.hop_limit(), Some(HOP_LIMIT));

        let (destination, source) = route.destination(false);
        for _ in 0..TRANSMIT_PACKET_COUNT {
            send(&mut socket, &[0; MAXIMUM_MESSAGE_SIZE], destination, source).unwrap();
        }
        assert_eq!(socket.send_queue(), TRANSMIT_PAYLOAD_SIZE);
    }

    #[test]
    fn a_flood_of_questions_gets_ten_unicast_answers_in_one_second() {
        let mut answers = (Duration::ZERO, 0);
        for (milliseconds, expected) in [(5_000, 10), (5_999, 0), (6_000, 10)] {
            let now = Duration::from_millis(milliseconds);
            let sent = (0..300).filter(|_| unicast_allowed(&mut answers, now));
            assert_eq!(sent.count(), expected);
        }
    }

    #[test]
    fn each_record_has_its_own_multicast_interval() {
        let ipv4 = IpAddress::v4(192, 0, 2, 2);
        let ipv6 = IpAddress::v6(0xfe80, 0, 0, 0, 0, 0, 0, 2);
        let addresses = Addresses::from(ipv4_subnets().as_slice());
        let start = Duration::from_secs(10);
        let wants_ipv4 = Question {
            wants_ipv4: true,
            known_ipv6: true,
            ..Question::default()
        };
        let mut times = MulticastTimes::new(start);
        times.record(ipv4, start, &wants_ipv4, &addresses);

        let held_back = |peer, milliseconds| {
            let mut question = Question::default();
            let now = start + Duration::from_millis(milliseconds);
            times.hold_back(peer, now, MINIMUM_MULTICAST_INTERVAL, &mut question);
            (question.known_ipv4, question.known_ipv6)
        };
        assert_eq!(held_back(ipv4, 999), (true, false));
        assert_eq!(held_back(ipv4, 1_000), (false, false));
        assert_eq!(held_back(ipv6, 0), (false, false), "another group");
    }

    #[test]
    fn the_default_label_uses_the_last_three_bytes_of_the_hardware_address() {
        assert_eq!(
            default_base(Some([0x02, 0x00, 0x5e, 0xa1, 0xb2, 0xc3]), 7),
            "xila-a1b2c3"
        );
        assert_eq!(default_base(None, 0xFFAB_CDEF), "xila-abcdef");
    }

    #[test]
    fn a_new_label_after_a_conflict_stays_a_valid_label() {
        assert_eq!(choose_label("kitchen", None), "kitchen");
        assert_eq!(choose_label("kitchen", Some(0x1f)), "kitchen-001f");
        let long = "a".repeat(MAXIMUM_HOST_NAME_LENGTH);
        let renamed = choose_label(&long, Some(0xffff));
        assert_eq!(renamed.len(), MAXIMUM_HOST_NAME_LENGTH);
        assert!(configuration::is_valid_host_name(&renamed));
    }

    #[task::test]
    async fn disabled_or_invalid_configuration_starts_no_task() {
        let _guard = TEST_MUTEX.lock().await;
        let network = initialize().await;
        let task_manager = crate::tests::task_manager();
        let file_system = network.virtual_file_system();
        let time = host_time_manager();
        let task = TaskManager::ROOT_TASK_IDENTIFIER;

        for directory in ["/configuration", "/configuration/system"] {
            match file_system
                .create_directory(task, &file_system::Path::from_str(directory))
                .await
            {
                Ok(()) | Err(io_error::Kind::AlreadyExists) => {}
                Err(error) => panic!("create_directory {directory}: {error}"),
            }
        }
        let path = file_system::Path::from_str(configuration::CONFIGURATION_PATH);
        assert_eq!(
            configuration::load(file_system, task).await,
            Configuration::default(),
            "no file"
        );
        for contents in [br#"{"enabled":false}"#.as_slice(), b"invalid JSON"] {
            let mut file = virtual_file_system::File::open(
                file_system,
                task,
                path,
                file_system::Flags::new(
                    file_system::AccessFlags::Write,
                    Some(file_system::CreateFlags::CREATE_TRUNCATE),
                    None,
                ),
            )
            .await
            .unwrap();
            file.write(contents).await.unwrap();
            file.close(file_system).await.unwrap();

            let started = Service::new(task_manager, network, time, file_system)
                .start(task)
                .await
                .unwrap();
            file_system.remove(task, path).await.unwrap();
            assert_eq!(started, None);
        }

        file_system.create_directory(task, &path).await.unwrap();
        let started = Service::new(task_manager, network, time, file_system)
            .start(task)
            .await
            .unwrap();
        file_system.remove(task, path).await.unwrap();
        assert_eq!(started, None);
    }
}
