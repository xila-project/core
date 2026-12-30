mod context;
mod device;
#[cfg(feature = "multicast_dns_lookup")]
mod local_name;
#[cfg(feature = "persistent_configuration")]
mod persistence;
mod query;
mod runner;
mod stack;

use alloc::{boxed::Box, vec, vec::Vec};
pub(crate) use context::SocketContext;
use core::net::IpAddr;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, rwlock::RwLock, signal::Signal};
use file_system::{
    DirectCharacterDevice, DirectSynchronousOperations, Path, Permission, Permissions, Special,
};
use portable_atomic_util::Arc;
use query::Query;
use runner::{StackRunner, WakeSignal};
use shared::future::{SingleCopy, single_copy};
use smoltcp::{
    phy::Device,
    socket::{icmp, tcp, udp},
};
pub(crate) use stack::StackInner;
use task::{SpawnerIdentifier, TaskIdentifier};
use users::names::SUDO_GROUP_IDENTIFIER;
use virtual_file_system::{ItemStatic, VirtualFileSystem};

use crate::{
    DnsQueryKind, IcmpSocket, ResolveResult, TcpSocket, UdpSocket,
    manager::{device::NetworkDevice, stack::Stack},
};
use io_error::{Kind, ResolveError, Result};

/// How long a TCP connection is silent before the socket asks its peer for an answer
/// (decision record 0464).
const TCP_KEEP_ALIVE: smoltcp::time::Duration = smoltcp::time::Duration::from_secs(60);
/// How long the peer of a TCP socket can give no answer. Two keep-alive packets go out in
/// this time.
const TCP_TIME_LIMIT: smoltcp::time::Duration = smoltcp::time::Duration::from_secs(180);

/// A TCP socket that finds a peer that disappeared, without a time limit from the caller.
fn new_tcp_socket(transmit_buffer_size: usize, receive_buffer_size: usize) -> tcp::Socket<'static> {
    let mut socket = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0u8; receive_buffer_size]),
        tcp::SocketBuffer::new(vec![0u8; transmit_buffer_size]),
    );
    socket.set_keep_alive(Some(TCP_KEEP_ALIVE));
    socket.set_timeout(Some(TCP_TIME_LIMIT));
    socket
}

pub(crate) fn get_smoltcp_time(time_manager: &time::Manager<'_>) -> smoltcp::time::Instant {
    // smoltcp stores signed microseconds. Saturate only at its representable
    // limit rather than wrapping into a negative timestamp.
    let micros = i64::try_from(time_manager.monotonic_now().as_micros()).unwrap_or(i64::MAX);
    smoltcp::time::Instant::from_micros(micros)
}

type StackList = Vec<Stack>;

/// The access to the node of an interface: its group is `sudo`. The commands
/// that change the interface need a file that is open for writing.
const INTERFACE_PERMISSIONS: Permissions = Permissions::new(
    Permission::READ_WRITE,
    Permission::READ_WRITE,
    Permission::Read,
    Special::NONE,
);

pub struct Manager {
    task_manager: &'static task::Manager,
    virtual_file_system: &'static VirtualFileSystem,
    time_manager: &'static time::Manager<'static>,
    pub(crate) random_device: &'static dyn DirectCharacterDevice,
    // Behind a pointer: a firmware that never calls `configure_tls` does not
    // pay for the service (core#1320).
    #[cfg(feature = "transport_layer_security")]
    tls: embassy_sync::once_lock::OnceLock<alloc::boxed::Box<crate::tls::Service>>,
    pub(crate) stacks: RwLock<CriticalSectionRawMutex, StackList>,
    /// Two saves of one interface use the same temporary file.
    #[cfg(feature = "persistent_configuration")]
    save_lock: embassy_sync::mutex::Mutex<CriticalSectionRawMutex, ()>,
}

#[cfg(test)]
pub(crate) static TEST_MANAGER: embassy_sync::once_lock::OnceLock<Manager> =
    embassy_sync::once_lock::OnceLock::new();

#[cfg(test)]
pub(crate) fn test_manager() -> &'static Manager {
    TEST_MANAGER
        .try_get()
        .expect("Network test manager not initialized")
}

pub fn initialize(
    task_manager: &'static task::Manager,
    virtual_file_system: &'static VirtualFileSystem,
    time_manager: &'static time::Manager<'static>,
    random_device: &'static dyn DirectCharacterDevice,
) -> Manager {
    Manager::new(
        task_manager,
        virtual_file_system,
        time_manager,
        random_device,
    )
}

impl Manager {
    /// The managers and devices of this manager, for a second test manager.
    #[cfg(test)]
    pub(crate) fn test_parts(
        &self,
    ) -> (
        &'static task::Manager,
        &'static VirtualFileSystem,
        &'static time::Manager<'static>,
        &'static dyn DirectCharacterDevice,
    ) {
        (
            self.task_manager,
            self.virtual_file_system,
            self.time_manager,
            self.random_device,
        )
    }

    pub fn new(
        task_manager: &'static task::Manager,
        virtual_file_system: &'static VirtualFileSystem,
        time_manager: &'static time::Manager<'static>,
        random_device: &'static dyn DirectCharacterDevice,
    ) -> Self {
        Manager {
            task_manager,
            virtual_file_system,
            time_manager,
            random_device,
            #[cfg(feature = "transport_layer_security")]
            tls: embassy_sync::once_lock::OnceLock::new(),
            stacks: RwLock::new(Vec::new()),
            #[cfg(feature = "persistent_configuration")]
            save_lock: embassy_sync::mutex::Mutex::new(()),
        }
    }

    /// Configure the shared TLS service. Return AlreadyExists if it was configured before.
    #[cfg(feature = "transport_layer_security")]
    pub fn configure_tls(
        &'static self,
        policy: crate::tls::TrustPolicy,
        slots: core::num::NonZeroUsize,
    ) -> Result<&'static crate::tls::Service> {
        let service = crate::tls::Service::new(self, self.time_manager, policy, slots)?;
        self.tls
            .init(alloc::boxed::Box::new(service))
            .map_err(|_| Kind::AlreadyExists)?;
        self.tls
            .try_get()
            .map(|service| &**service)
            .ok_or(Kind::InvalidState)
    }

    #[cfg(feature = "transport_layer_security")]
    pub(crate) fn tls_file_system(&self) -> &'static VirtualFileSystem {
        self.virtual_file_system
    }

    #[cfg(test)]
    pub(crate) fn virtual_file_system(&self) -> &'static VirtualFileSystem {
        self.virtual_file_system
    }

    fn generate_seed(&self) -> Result<u64> {
        let mut buffer = [0u8; 8];
        self.random_device
            .read_sync(&mut buffer, 0)
            .map_err(|_| Kind::InputOutput)?;
        Ok(u64::from_le_bytes(buffer))
    }

    /// A random 32-bit value from the random device, or `None` when the device
    /// fails or returns fewer than 4 bytes (logged once). Used for query
    /// jitter, which then falls back to zero.
    pub(crate) fn random_u32(&self) -> Option<u32> {
        use portable_atomic::{AtomicBool, Ordering};
        static FAILURE_LOGGED: AtomicBool = AtomicBool::new(false);
        let mut buffer = [0u8; 4];
        match self.random_device.read_sync(&mut buffer, 0) {
            Ok(4) => Some(u32::from_le_bytes(buffer)),
            Ok(_) | Err(_) => {
                if !FAILURE_LOGGED.swap(true, Ordering::Relaxed) {
                    log::warning!(
                        "network: the random device did not return 4 bytes; jitter falls back to zero"
                    );
                }
                None
            }
        }
    }

    /// A random duration from zero up to `span`, from the random device; zero
    /// when the device fails.
    pub(crate) fn random_up_to(&self, span: core::time::Duration) -> core::time::Duration {
        match self.random_u32() {
            Some(value) => {
                let nanos = (u128::from(value) * span.as_nanos() / u128::from(u32::MAX))
                    .min(u64::MAX as u128);
                core::time::Duration::from_nanos(nanos as u64)
            }
            None => core::time::Duration::ZERO,
        }
    }

    /// Select the named interface, or the first available one.
    ///
    /// An unknown name is `DeviceUnavailable`; having no usable interface at all
    /// is `NetworkDown`, so callers can tell a typo from a missing network.
    #[inline(never)]
    pub(crate) fn select_stack(
        stacks: &StackList,
        interface_name: Option<&str>,
    ) -> SingleCopy<impl Future<Output = Result<Stack>>> {
        single_copy(Self::select_stack_body(stacks, interface_name))
    }

    async fn select_stack_body(stacks: &StackList, interface_name: Option<&str>) -> Result<Stack> {
        for stack in stacks {
            let selected = stack
                .with(|stack| match interface_name {
                    Some(name) => stack.name == name,
                    None => stack.is_available(),
                })
                .await;
            if selected {
                return Ok(stack.clone());
            }
        }

        Err(match interface_name {
            Some(_) => Kind::DeviceUnavailable,
            None => Kind::NetworkDown,
        })
    }

    /// Mount an interface at `/devices/network/<name>`. The task that mounts it
    /// must be root, which then owns the node. Each user who can reach the node
    /// can read the state of the interface. Only root and the members of the
    /// `sudo` group can change it.
    pub async fn mount_interface(
        &self,
        task: TaskIdentifier,
        name: &str,
        mut device: impl Device + 'static,
        controller_device: impl DirectCharacterDevice + 'static,
        spawner: Option<SpawnerIdentifier>,
    ) -> Result<()> {
        let mut stacks = self.stacks.write().await;

        if Self::select_stack(&stacks, Some(name)).await.is_ok() {
            return Err(Kind::AlreadyExists);
        }

        let random_seed = self.generate_seed()?;
        let now = get_smoltcp_time(self.time_manager);

        #[allow(unused_mut)]
        let mut stack_inner = StackInner::new(
            name,
            &mut device,
            controller_device,
            random_seed,
            now,
            self.time_manager,
        );

        #[cfg(feature = "persistent_configuration")]
        alloc::boxed::Box::pin(persistence::restore(
            &mut stack_inner,
            self.virtual_file_system,
            task,
        ))
        .await;

        // Create a wake signal for runner/stack communication
        let wake_signal: WakeSignal = Arc::new(Signal::new());

        let stack = Stack::new(stack_inner, wake_signal.clone());

        let mut runner = StackRunner::new(stack.clone(), device, wake_signal);

        let path = Path::NETWORK_DEVICES
            .join(Path::from_str(name))
            .ok_or(Kind::InvalidArgument)?;

        let network_device = NetworkDevice::new(stack.clone());

        match self
            .virtual_file_system
            .create_directory(task, &Path::NETWORK_DEVICES)
            .await
        {
            Ok(_) => {}
            Err(Kind::AlreadyExists) => {}
            Err(e) => return Err(e),
        };

        match self.virtual_file_system.remove(task, &path).await {
            Ok(_) => {}
            Err(Kind::NotFound) => {}
            Err(e) => return Err(e),
        };

        self.virtual_file_system
            .mount_static_with_access(
                task,
                &path,
                ItemStatic::CharacterDevice(Box::leak(Box::new(network_device))),
                Some(SUDO_GROUP_IDENTIFIER),
                INTERFACE_PERMISSIONS,
            )
            .await?;

        // Start the runner last. It never ends, so a failure of a later step
        // would leave a task that owns the driver.
        if let Err(error) = self
            .task_manager
            .spawn(
                task,
                "Network Interface Runner",
                spawner,
                move |_| async move {
                    runner.run().await;
                },
            )
            .await
        {
            if let Err(unmount_error) = self.virtual_file_system.unmount(&path, true).await {
                log::warning!("Failed to unmount the interface {name}: {unmount_error}");
            }
            return Err(error.into());
        }

        stacks.push(stack);

        Ok(())
    }

    /// Store the present configuration of an interface. The next mount applies
    /// it. The user of `task` must be root.
    ///
    /// This is a native function and not a device control, so that a
    /// WebAssembly guest cannot start a save. The function stores the present
    /// values, whoever set them, for example a guest before the save. Set or
    /// show the values immediately before the call.
    ///
    /// Return `OperationNotPermitted` for another user, `DeviceUnavailable` for an
    /// unknown name, `Unsupported` without the `persistent_configuration`
    /// feature or for an interface that is not Ethernet or Wi-Fi,
    /// `InvalidState` without DHCP and without an IPv4 address, and
    /// `InvalidData` for values that the mount would not apply.
    pub async fn save_configuration(
        &self,
        task: TaskIdentifier,
        interface_name: &str,
    ) -> Result<()> {
        #[cfg(feature = "persistent_configuration")]
        return persistence::save(self, task, interface_name).await;
        #[cfg(not(feature = "persistent_configuration"))]
        {
            let _ = (task, interface_name);
            Err(Kind::Unsupported)
        }
    }

    #[inline(never)]
    pub fn resolve(
        &self,
        host: &str,
        kind: DnsQueryKind,
        stop_on_first_match: bool,
        interface_name: Option<&str>,
    ) -> SingleCopy<impl Future<Output = ResolveResult<Vec<IpAddr>>>> {
        single_copy(self.resolve_body(host, kind, stop_on_first_match, interface_name))
    }

    async fn resolve_body(
        &self,
        host: &str,
        kind: DnsQueryKind,
        stop_on_first_match: bool,
        interface_name: Option<&str>,
    ) -> ResolveResult<Vec<IpAddr>> {
        if let Ok(host) = host.parse() {
            return Ok(vec![host]);
        }

        // Release the list before the wait: `mount_interface` needs it.
        let stack = {
            let stacks = self.stacks.read().await;
            Self::select_stack(&stacks, interface_name)
                .await
                .map_err(|error| match error {
                    Kind::DeviceUnavailable => ResolveError::NoInterface,
                    _ => ResolveError::NetworkDown,
                })?
        };

        #[cfg(feature = "multicast_dns_lookup")]
        if let Some(name) = local_name::strip_local(host) {
            let identifier = self.random_u32().unwrap_or_default() as u16;
            // On the heap: each program that connects holds this future.
            let lookup = local_name::lookup(&stack, name, kind, identifier);
            return alloc::boxed::Box::pin(lookup).await;
        }

        let stack = &stack;
        resolve_queries(kind, stop_on_first_match, |query_kind| async move {
            Query::start(stack, host, query_kind).await?.result().await
        })
        .await
    }

    /// Whether the selected interface, or the first available one, has at
    /// least one IP address: the signal that the network is up for clients.
    pub async fn has_ip_address(&self, interface_name: Option<&str>) -> bool {
        let stacks = self.stacks.read().await;
        match Self::select_stack(&stacks, interface_name).await {
            Ok(stack) => stack.with(|s| s.get_ip_addresses_count() > 0).await,
            Err(_) => false,
        }
    }

    /// Create a TCP socket. A silent connection sends a keep-alive packet each 60 seconds,
    /// and the connection ends when the peer sends nothing for 180 seconds. Change these
    /// values with [`TcpSocket::set_keep_alive`] and [`TcpSocket::set_timeout`].
    pub async fn new_tcp_socket(
        &self,
        transmit_buffer_size: usize,
        receive_buffer_size: usize,
        interface_name: Option<&str>,
    ) -> Result<TcpSocket> {
        let stacks = self.stacks.read().await;

        let stack = Self::select_stack(&stacks, interface_name).await?;

        let socket = new_tcp_socket(transmit_buffer_size, receive_buffer_size);
        let handle = stack.with_mutable(|s| s.add_socket(socket)).await;

        let context = SocketContext {
            handle,
            stack: stack.clone(),
            closed: false,
            was_connected: false,
            #[cfg(feature = "transport_layer_security")]
            tls_slot: None,
        };

        Ok(TcpSocket::new(context))
    }

    pub async fn new_udp_socket(
        &self,
        transmit_buffer_size: usize,
        receive_buffer_size: usize,
        receive_meta_buffer_size: usize,
        transmit_meta_buffer_size: usize,
        interface_name: Option<&str>,
    ) -> Result<UdpSocket> {
        let stacks = self.stacks.read().await;

        let stack = Self::select_stack(&stacks, interface_name).await?;

        let context = add_udp_socket(
            &stack,
            transmit_buffer_size,
            receive_buffer_size,
            receive_meta_buffer_size,
            transmit_meta_buffer_size,
        )
        .await;

        Ok(UdpSocket::new(context))
    }

    pub async fn new_icmp_socket(
        &self,
        receive_buffer_size: usize,
        transmit_buffer_size: usize,
        receive_meta_buffer_size: usize,
        transmit_meta_buffer_size: usize,
        interface_name: Option<&str>,
    ) -> Result<IcmpSocket> {
        let stacks = self.stacks.read().await;

        let stack = Self::select_stack(&stacks, interface_name).await?;

        let receive_buffer = icmp::PacketBuffer::new(
            vec![icmp::PacketMetadata::EMPTY; receive_meta_buffer_size],
            vec![0u8; receive_buffer_size],
        );
        let transmit_buffer = icmp::PacketBuffer::new(
            vec![icmp::PacketMetadata::EMPTY; transmit_meta_buffer_size],
            vec![0u8; transmit_buffer_size],
        );

        let socket = icmp::Socket::new(receive_buffer, transmit_buffer);
        let handle = stack.with_mutable(|s| s.add_socket(socket)).await;

        let context = SocketContext {
            handle,
            stack: stack.clone(),
            closed: false,
            was_connected: false,
            #[cfg(feature = "transport_layer_security")]
            tls_slot: None,
        };

        let socket = IcmpSocket::new(context);

        Ok(socket)
    }
}

/// Add a UDP socket that is not bound to `stack`.
async fn add_udp_socket(
    stack: &Stack,
    transmit_buffer_size: usize,
    receive_buffer_size: usize,
    receive_meta_buffer_size: usize,
    transmit_meta_buffer_size: usize,
) -> SocketContext {
    let receive_meta_buffer = udp::PacketBuffer::new(
        vec![udp::PacketMetadata::EMPTY; receive_meta_buffer_size],
        vec![0u8; receive_buffer_size],
    );
    let transmit_meta_buffer = udp::PacketBuffer::new(
        vec![udp::PacketMetadata::EMPTY; transmit_meta_buffer_size],
        vec![0u8; transmit_buffer_size],
    );

    let socket = udp::Socket::new(receive_meta_buffer, transmit_meta_buffer);
    let handle = stack.with_mutable(|s| s.add_socket(socket)).await;

    SocketContext {
        handle,
        stack: stack.clone(),
        closed: false,
        was_connected: false,
        #[cfg(feature = "transport_layer_security")]
        tls_slot: None,
    }
}

async fn resolve_queries<F: core::future::Future<Output = ResolveResult<Vec<IpAddr>>>>(
    kind: DnsQueryKind,
    stop_on_first_match: bool,
    mut query: impl FnMut(DnsQueryKind) -> F,
) -> ResolveResult<Vec<IpAddr>> {
    let query_types = [
        DnsQueryKind::A,
        DnsQueryKind::Aaaa,
        DnsQueryKind::Cname,
        DnsQueryKind::Soa,
        DnsQueryKind::Ns,
    ];

    let mut resolved_addresses = vec![];
    let mut query_succeeded = false;
    let mut query_error = None;

    for query_kind in query_types {
        if !kind.contains(query_kind) {
            continue;
        }

        match query(query_kind).await {
            Ok(addresses) => {
                query_succeeded = true;
                resolved_addresses.extend(addresses);

                if stop_on_first_match && !resolved_addresses.is_empty() {
                    break;
                }
            }
            Err(error) => {
                // Prefer a specific cause over smoltcp's generic query failure.
                if query_error.is_none() || query_error == Some(ResolveError::Failure) {
                    query_error = Some(error);
                }
            }
        }
    }

    if !query_succeeded && let Some(error) = query_error {
        return Err(error);
    }

    Ok(resolved_addresses)
}

#[cfg(test)]
#[allow(
    clippy::disallowed_types,
    reason = "host-only unit tests use std atomics"
)]
mod clock_tests {
    extern crate std;

    use super::*;
    use core::time::Duration;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Clock(AtomicU64);
    impl time::MonotonicClock for Clock {
        fn now(&self) -> Duration {
            Duration::from_micros(self.0.load(Ordering::Relaxed))
        }
    }

    #[test]
    fn smoltcp_uses_monotonic_microseconds_and_saturates_without_rewinding() {
        let clock = Clock(AtomicU64::new(10_123));
        let manager =
            time::Manager::with_monotonic_clock(&testing_support::TimeDevice, &clock).unwrap();
        assert_eq!(get_smoltcp_time(&manager).total_micros(), 10_123);
        clock.0.store(i64::MAX as u64 + 1, Ordering::Relaxed);
        assert_eq!(get_smoltcp_time(&manager).total_micros(), i64::MAX);
    }
}

#[cfg(test)]
mod dns_tests {
    use embassy_futures::block_on;

    use super::*;

    #[task::test]
    async fn an_address_needs_no_query() {
        let manager = crate::tests::initialize().await;
        // A query needs an interface, and this one does not exist.
        let resolve = async |host| {
            let kind = DnsQueryKind::A | DnsQueryKind::Aaaa;
            manager.resolve(host, kind, true, Some("absent0")).await
        };

        assert_eq!(resolve("192.0.2.1").await, Ok(vec![[192, 0, 2, 1].into()]));
        assert_eq!(
            resolve("::1").await,
            Ok(vec![core::net::Ipv6Addr::LOCALHOST.into()])
        );
        for name in ["192.168.001.001", "+192.0.2.1"] {
            assert_eq!(resolve(name).await, Err(ResolveError::NoInterface));
        }
    }

    #[test]
    fn resolves_aaaa_after_a_fails() {
        let ipv6 = IpAddr::from([0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        let mut queries = vec![];

        let result = block_on(resolve_queries(
            DnsQueryKind::A | DnsQueryKind::Aaaa,
            true,
            |kind| {
                queries.push(kind);
                core::future::ready(match kind {
                    DnsQueryKind::A => Err(ResolveError::Failure),
                    DnsQueryKind::Aaaa => Ok(vec![ipv6]),
                    _ => panic!("unexpected query: {kind:?}"),
                })
            },
        ));

        assert_eq!(queries, [DnsQueryKind::A, DnsQueryKind::Aaaa]);
        assert_eq!(result, Ok(vec![ipv6]));
    }

    #[test]
    fn stops_after_first_address_when_requested() {
        let ipv4 = IpAddr::from([192, 0, 2, 1]);
        let ipv6 = IpAddr::from([0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);

        for stop_on_first_match in [true, false] {
            let result = block_on(resolve_queries(
                DnsQueryKind::A | DnsQueryKind::Aaaa,
                stop_on_first_match,
                async |kind| match kind {
                    DnsQueryKind::A => Ok(vec![ipv4]),
                    DnsQueryKind::Aaaa => Ok(vec![ipv6]),
                    _ => panic!("unexpected query: {kind:?}"),
                },
            ));

            let expected = if stop_on_first_match {
                vec![ipv4]
            } else {
                vec![ipv4, ipv6]
            };
            assert_eq!(result, Ok(expected));
        }
    }

    #[test]
    fn successful_query_with_no_addresses_still_counts_as_success() {
        let result = block_on(resolve_queries(
            DnsQueryKind::A | DnsQueryKind::Aaaa,
            true,
            async |kind| match kind {
                DnsQueryKind::A => Ok(vec![]),
                DnsQueryKind::Aaaa => Err(ResolveError::Failure),
                _ => panic!("unexpected query: {kind:?}"),
            },
        ));

        assert_eq!(result, Ok(vec![]));
    }

    #[test]
    fn returns_specific_error_only_if_every_query_fails() {
        for errors in [
            [ResolveError::Failure, ResolveError::NameTooLong],
            [ResolveError::NameTooLong, ResolveError::Failure],
        ] {
            let result = block_on(resolve_queries(
                DnsQueryKind::A | DnsQueryKind::Aaaa,
                false,
                async |kind| match kind {
                    DnsQueryKind::A => Err(errors[0]),
                    DnsQueryKind::Aaaa => Err(errors[1]),
                    _ => panic!("unexpected query: {kind:?}"),
                },
            ));
            assert_eq!(result, Err(ResolveError::NameTooLong));
        }
    }

    #[test]
    fn an_unknown_interface_is_not_a_missing_network() {
        let stacks = StackList::new();
        assert_eq!(
            block_on(Manager::select_stack(&stacks, Some("wlan9"))).err(),
            Some(Kind::DeviceUnavailable)
        );
        assert_eq!(
            block_on(Manager::select_stack(&stacks, None)).err(),
            Some(Kind::NetworkDown)
        );
    }

    #[test]
    fn every_query_failing_with_the_generic_failure_stays_generic() {
        let result = block_on(resolve_queries(
            DnsQueryKind::A | DnsQueryKind::Aaaa,
            false,
            async |_| Err(ResolveError::Failure),
        ));
        // Never promoted to a confirmed negative answer without evidence.
        assert_eq!(result, Err(ResolveError::Failure));
    }
}
