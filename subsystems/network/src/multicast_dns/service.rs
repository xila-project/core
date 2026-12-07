//! The multicast DNS responder task.
//!
//! The task waits for an interface address, joins the multicast groups,
//! probes for the host name, announces it and then answers queries. See the
//! [module documentation](super) for the behaviour that RFC 6762 asks for and
//! the parts that this responder leaves out.

use alloc::{boxed::Box, format, string::String};
use core::{
    future::poll_fn,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    task::Poll,
    time::Duration,
};

use embassy_futures::select::{Either, select};
use smoltcp::{
    socket::udp,
    wire::{IpAddress, IpEndpoint},
};
use task::{Manager as TaskManager, TaskIdentifier};

use super::{
    configuration::{self, Configuration, MAXIMUM_HOST_NAME_LENGTH},
    message::{self, Addresses, Event, MAXIMUM_MESSAGE_SIZE, Name},
};
use crate::{Manager, Port, UdpSocket};
use io_error::Result;

/// The port of multicast DNS.
const PORT: u16 = 5353;

/// The IPv4 group of multicast DNS.
const IPV4_GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);

/// The IPv6 group of multicast DNS.
const IPV6_GROUP: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 0xfb);

/// The hop limit of every message (RFC 6762 section 11).
const HOP_LIMIT: u8 = 255;

/// The receive buffer: three queries of up to 768 bytes in total. A query
/// larger than the buffer is dropped.
const RECEIVE_PAYLOAD_SIZE: usize = 768;
const RECEIVE_PACKET_COUNT: usize = 3;

/// The transmit buffer: two messages of up to 512 bytes in total.
const TRANSMIT_PAYLOAD_SIZE: usize = MAXIMUM_MESSAGE_SIZE;
const TRANSMIT_PACKET_COUNT: usize = 2;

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

/// A record is not sent to the group again within this time (RFC 6762
/// section 6).
const MINIMUM_MULTICAST_INTERVAL: Duration = Duration::from_secs(1);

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
        }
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
        let service = move |_| async move {
            run(network, time, host_name).await;
        };
        let name = "Multicast DNS responder";
        match executor {
            Some(executor) => {
                self.task_manager
                    .spawn_on_executor(task, name, executor, service)
                    .await
            }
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
            let length = base.len().min(MAXIMUM_HOST_NAME_LENGTH - 5);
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

/// The state of the responder between two messages.
struct Responder {
    network: &'static Manager,
    time: &'static time::Manager<'static>,
    socket: UdpSocket,
    label: String,
    addresses: Addresses,
    /// The monotonic time of the last message sent to the group.
    last_multicast: Option<Duration>,
    /// The message that is being built, allocated once.
    scratch: Box<[u8]>,
}

/// What ended a session.
enum SessionEnd {
    /// Another host uses the name.
    Conflict,
}

async fn run(
    network: &'static Manager,
    time: &'static time::Manager<'static>,
    configured: Option<String>,
) {
    let mut socket = loop {
        while !network.has_ip_address(None).await {
            task::sleep(NETWORK_POLL_INTERVAL).await;
        }
        match open_socket(network).await {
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

    let mut conflicts: u32 = 0;
    let mut suffix = None;
    loop {
        let addresses = socket.interface_addresses().await;
        if addresses.is_empty() {
            task::sleep(NETWORK_POLL_INTERVAL).await;
            continue;
        }
        let mut responder = Responder {
            network,
            time,
            socket,
            label: choose_label(&base, suffix),
            addresses,
            last_multicast: None,
            scratch: alloc::vec![0u8; MAXIMUM_MESSAGE_SIZE].into_boxed_slice(),
        };
        let SessionEnd::Conflict = responder.session().await;
        log::warning!(
            "multicast DNS: another host uses {}.local; choosing a new name",
            responder.label
        );
        socket = responder.socket;
        conflicts = conflicts.saturating_add(1);
        suffix = Some(network.random_u32().unwrap_or(conflicts) as u16);
        if conflicts >= CONFLICT_LIMIT {
            task::sleep(CONFLICT_DELAY).await;
        }
    }
}

async fn open_socket(network: &'static Manager) -> Result<UdpSocket> {
    let mut socket = network
        .new_udp_socket(
            TRANSMIT_PAYLOAD_SIZE,
            RECEIVE_PAYLOAD_SIZE,
            RECEIVE_PACKET_COUNT,
            TRANSMIT_PACKET_COUNT,
            None,
        )
        .await?;
    let result = async {
        socket.bind(Port::from_inner(PORT)).await?;
        socket.set_hop_limit(Some(HOP_LIMIT)).await;
        let ipv4 = socket.join_multicast_group(IpAddr::V4(IPV4_GROUP)).await;
        if let Err(error) = &ipv4 {
            log::warning!("multicast DNS: cannot join the IPv4 group ({error})");
        }
        let ipv6 = socket.join_multicast_group(IpAddr::V6(IPV6_GROUP)).await;
        if let Err(error) = &ipv6 {
            log::warning!("multicast DNS: cannot join the IPv6 group ({error})");
        }
        if ipv4.is_err() && ipv6.is_err() {
            ipv4?;
        }
        Ok(())
    }
    .await;
    match result {
        Ok(()) => Ok(socket),
        Err(error) => {
            socket.close().await;
            Err(error)
        }
    }
}

impl Responder {
    /// Probe for the name, announce it and answer queries until another host
    /// takes the name.
    async fn session(&mut self) -> SessionEnd {
        task::sleep(self.network.random_up_to(FIRST_PROBE_DELAY)).await;
        for _ in 0..PROBE_COUNT {
            self.send_probe().await;
            if self.listen(PROBE_INTERVAL, true).await {
                return SessionEnd::Conflict;
            }
        }
        for _ in 0..ANNOUNCEMENT_COUNT {
            self.send_announcement().await;
            if self.listen(ANNOUNCEMENT_INTERVAL, false).await {
                return SessionEnd::Conflict;
            }
        }
        log::information!("multicast DNS: {}.local", self.label);
        loop {
            if self.listen(ADDRESS_CHECK_INTERVAL, false).await {
                return SessionEnd::Conflict;
            }
            let addresses = self.socket.interface_addresses().await;
            if addresses != self.addresses {
                self.addresses = addresses;
                if !self.addresses.is_empty() {
                    self.send_announcement().await;
                }
            }
        }
    }

    /// Receive messages for `duration`. Answer the questions about the name
    /// unless the responder is `probing`. Return true at the first conflict.
    async fn listen(&mut self, duration: Duration, probing: bool) -> bool {
        match select(self.receive(probing), task::sleep(duration)).await {
            Either::First(()) => true,
            Either::Second(()) => false,
        }
    }

    /// Handle received messages. Return at the first conflict.
    async fn receive(&mut self, probing: bool) {
        let name = Name::new(&self.label);
        let addresses = self.addresses;
        let time = self.time;
        let scratch = &mut self.scratch;
        let last_multicast = &mut self.last_multicast;
        poll_fn(|cx| {
            self.socket.poll_with_mutable(cx, |socket, cx| {
                loop {
                    let (event, source) = match socket.recv() {
                        Ok((data, metadata)) => {
                            (message::read(data, &name, &addresses, probing), metadata)
                        }
                        Err(udp::RecvError::Exhausted) => {
                            socket.register_recv_waker(cx.waker());
                            return Poll::Pending;
                        }
                        Err(udp::RecvError::Truncated) => continue,
                    };
                    match event {
                        Event::Ignore => {}
                        Event::Conflict => return Poll::Ready(()),
                        Event::Question(question) if !probing => {
                            let legacy = source.endpoint.port != PORT;
                            let Some(length) = message::write_answer(
                                scratch, &name, &addresses, &question, legacy,
                            ) else {
                                continue;
                            };
                            if length == 0 {
                                continue;
                            }
                            let unicast = legacy || question.unicast;
                            let now = time.monotonic_now();
                            if !unicast
                                && last_multicast.is_some_and(|last| {
                                    now.saturating_sub(last) < MINIMUM_MULTICAST_INTERVAL
                                })
                            {
                                continue;
                            }
                            let destination = if unicast {
                                source.endpoint
                            } else {
                                group_endpoint(source.endpoint.addr)
                            };
                            if send(socket, &scratch[..length], destination, &addresses).is_ok()
                                && !unicast
                            {
                                *last_multicast = Some(now);
                            }
                        }
                        Event::Question(_) => {}
                    }
                }
            })
        })
        .await
    }

    async fn send_probe(&mut self) {
        let name = Name::new(&self.label);
        if let Some(length) = message::write_probe(&mut self.scratch, &name, &self.addresses) {
            self.send_to_groups(length).await;
        }
    }

    async fn send_announcement(&mut self) {
        let name = Name::new(&self.label);
        if let Some(length) = message::write_announcement(&mut self.scratch, &name, &self.addresses)
        {
            self.send_to_groups(length).await;
        }
    }

    /// Send the message in the scratch buffer to the IPv4 group, and to the
    /// IPv6 group when the interface has an IPv6 address.
    async fn send_to_groups(&mut self, length: usize) {
        let addresses = self.addresses;
        let scratch = &self.scratch[..length];
        let time = self.time;
        let last_multicast = &mut self.last_multicast;
        self.socket
            .with_mutable(|socket| {
                for group in [
                    addresses.first_ipv4().map(|_| IpAddress::from(IPV4_GROUP)),
                    addresses.first_ipv6().map(|_| IpAddress::from(IPV6_GROUP)),
                ]
                .into_iter()
                .flatten()
                {
                    if send(socket, scratch, group_endpoint(group), &addresses).is_ok() {
                        *last_multicast = Some(time.monotonic_now());
                    }
                }
            })
            .await;
    }
}

/// The endpoint of the multicast group that has the address family of `peer`.
fn group_endpoint(peer: IpAddress) -> IpEndpoint {
    let group = match peer {
        IpAddress::Ipv4(_) => IpAddress::from(IPV4_GROUP),
        IpAddress::Ipv6(_) => IpAddress::from(IPV6_GROUP),
    };
    IpEndpoint::new(group, PORT)
}

/// Queue a message. The source is an address of the interface that has the
/// family of the destination. A full transmit buffer drops the message: a
/// querier asks again, and the announcement is repeated.
fn send(
    socket: &mut udp::Socket<'_>,
    data: &[u8],
    destination: IpEndpoint,
    addresses: &Addresses,
) -> core::result::Result<(), udp::SendError> {
    let source = match destination.addr {
        IpAddress::Ipv4(_) => addresses.first_ipv4().map(IpAddr::V4),
        IpAddress::Ipv6(_) => addresses.first_ipv6().map(IpAddr::V6),
    };
    let mut metadata = udp::UdpMetadata::from(destination);
    metadata.local_address = source.map(IpAddress::from);
    socket.send_slice(data, metadata)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UdpMetadata, sntp::support::host_time_manager, tests::initialize};
    use alloc::vec::Vec;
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
        let answer = match select(run(network, time, Some(String::from("test-host"))), asking).await
        {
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

    #[task::test]
    async fn a_conflicting_announcement_ends_the_session() {
        let _guard = TEST_MUTEX.lock().await;
        let network = initialize().await;
        let time = host_time_manager();
        let socket = open_socket(network).await.unwrap();
        let addresses = socket.interface_addresses().await;
        let mut responder = Responder {
            network,
            time,
            socket,
            label: String::from("conflict-host"),
            addresses,
            last_multicast: None,
            scratch: alloc::vec![0u8; MAXIMUM_MESSAGE_SIZE].into_boxed_slice(),
        };

        // Another host claims the name with another address.
        let mut other = Addresses::new();
        other.push(IpAddr::V4(Ipv4Addr::new(192, 0, 2, 99)));
        let mut buffer = [0u8; MAXIMUM_MESSAGE_SIZE];
        let length =
            message::write_announcement(&mut buffer, &Name::new("conflict-host"), &other).unwrap();
        let mut other_socket = network.new_udp_socket(512, 512, 4, 4, None).await.unwrap();
        other_socket.bind_ephemeral().await.unwrap();
        other_socket
            .write_to(&buffer[..length], &group())
            .await
            .unwrap();

        let SessionEnd::Conflict = responder.session().await;
        responder.socket.close().await;
        other_socket.close().await;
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
    async fn disabled_configuration_starts_no_task() {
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
        file.write(br#"{"enabled":false}"#).await.unwrap();
        file.close(file_system).await.unwrap();

        let started = Service::new(task_manager, network, time, file_system)
            .start(task)
            .await
            .unwrap();
        file_system.remove(task, path).await.unwrap();
        assert_eq!(started, None);
    }
}
