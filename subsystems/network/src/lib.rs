#![warn(unreachable_pub, clippy::wildcard_imports)]
#![no_std]

extern crate alloc;

#[cfg(test)]
extern crate std;

mod configuration_file;
mod device;
mod error;
mod fundamentals;
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
mod manager;
#[cfg(feature = "mqtt")]
pub mod mqtt;
#[cfg(any(feature = "multicast_dns", feature = "multicast_dns_lookup"))]
pub mod multicast_dns;
pub mod sntp;
mod socket;
#[cfg(any(feature = "mqtt", feature = "tcp_client_device"))]
mod stream;
#[cfg(feature = "tcp_client_device")]
pub mod tcp_client;

/// Whether `Manager::save_configuration` stores a configuration: the
/// `persistent_configuration` feature.
pub const STORES_CONFIGURATION: bool = cfg!(feature = "persistent_configuration");

pub use device::{
    ADD_DNS_SERVER, ADD_IP_ADDRESS, ADD_ROUTE, CHECK_DHCP_LEASE, GET_DHCP_STATE, GET_DNS_SERVER,
    GET_DNS_SERVER_COUNT, GET_HARDWARE_ADDRESS, GET_IP_ADDRESS, GET_IP_ADDRESS_COUNT, GET_KIND,
    GET_MAXIMUM_BURST_SIZE, GET_MAXIMUM_TRANSMISSION_UNIT, GET_ROUTE, GET_ROUTE_COUNT, GET_STATE,
    IS_LINK_UP, LoopbackControllerDevice, OptionalUsizeAbi, REMOVE_DNS_SERVER, REMOVE_IP_ADDRESS,
    REMOVE_ROUTE, SET_DHCP_STATE, SET_HARDWARE_ADDRESS, SET_STATE, create_loopback_device,
};
pub use error::ResolveResult;
pub use fundamentals::{
    DnsQueryKind, InterfaceKind, IpAddressAbi, IpCidrAbi, MacAddress, OptionalDurationAbi, Route,
    RouteAbi,
};
pub use manager::{Manager, initialize};
pub(crate) use manager::{SocketContext, get_smoltcp_time};
#[cfg(test)]
pub(crate) use manager::{TEST_MANAGER, test_manager};
pub use smoltcp::{
    socket::{icmp::Endpoint as IcmpEndpoint, udp::UdpMetadata},
    wire::{IpCidr, IpListenEndpoint},
};
pub use socket::{IcmpSocket, TcpSocket, UdpSocket};

#[cfg(test)]
mod tests {
    use alloc::boxed::Box;
    use core::net::Ipv4Addr;
    use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
    use file_system::AccessFlags;
    use virtual_file_system::{File, hierarchy::create_default_hierarchy};

    use super::*;

    testing_support::instantiate_global_allocator!();

    pub(crate) static TEST_TASK_MANAGER: embassy_sync::once_lock::OnceLock<&'static task::Manager> =
        embassy_sync::once_lock::OnceLock::new();

    /// Wait as a poll does, until the probe of one opening reports an event.
    #[cfg(any(feature = "mqtt", feature = "tcp_client_device"))]
    pub(crate) async fn wait_ready(
        device: &dyn file_system::CharacterDevice,
        context: &file_system::Context,
        interests: file_system::ReadyEvents,
    ) -> file_system::ReadyEvents {
        let probe = context.share();
        let waiter = core::pin::pin!(file_system::readiness::ReadinessWaiter::default());
        core::future::poll_fn(|cx| {
            waiter.as_ref().register(cx.waker()).unwrap();
            let events = device.readiness(&probe, interests).unwrap().unwrap();
            if events.is_empty() {
                core::task::Poll::Pending
            } else {
                core::task::Poll::Ready(events)
            }
        })
        .await
    }

    pub(crate) async fn initialize() -> &'static crate::Manager {
        static INITIALIZE_MUTEX: Mutex<CriticalSectionRawMutex, bool> = Mutex::new(false);

        let mut initialized = INITIALIZE_MUTEX.lock().await;

        if *initialized {
            return crate::test_manager();
        }

        *initialized = true;

        static RANDOM_DEVICE: testing_support::RandomDevice = testing_support::RandomDevice;
        static TIME_DEVICE: testing_support::TimeDevice = testing_support::TimeDevice;

        let task_manager = Box::leak(Box::new(task::Manager::new()));
        TEST_TASK_MANAGER.get_or_init(|| task_manager);
        // Tests run on separate test-harness executors, unknown to this manager.
        // Its root and the stack runner live on one shared executor thread.
        let spawner = task::test_executor::new_thread_executor(task_manager).await;
        let (_, task) = task_manager
            .spawn_send(
                task::Manager::ROOT_TASK_IDENTIFIER,
                "Network tests",
                Some(spawner),
                |_| core::future::pending::<()>(),
            )
            .unwrap();

        log::initialize(&testing_support::logger::Logger).unwrap();

        let user_manager = Box::leak(Box::new(users::Manager::new()));

        let time_manager = Box::leak(Box::new(time::Manager::new(&TIME_DEVICE).unwrap()));

        let memory_device = file_system::MemoryDevice::<512>::new_static(10 * 1024 * 1024);

        let root_file_system =
            little_fs::FileSystem::get_or_format(memory_device, little_fs::Options::new(512))
                .unwrap();

        let virtual_file_system = Box::leak(Box::new(
            virtual_file_system::initialize(
                task_manager,
                user_manager,
                time_manager,
                root_file_system,
                1,
            )
            .unwrap(),
        ));

        create_default_hierarchy(virtual_file_system, task)
            .await
            .unwrap();

        let network_manager = crate::TEST_MANAGER.get_or_init(|| {
            crate::Manager::new(
                task_manager,
                virtual_file_system,
                time_manager,
                &RANDOM_DEVICE,
            )
        });

        // `mount_interface` spawns its runner on the calling executor.
        task_manager
            .spawn_send(task, "Mount loopback", Some(spawner), move |_| async move {
                let (device, controller_device) = crate::create_loopback_device();
                network_manager
                    .mount_interface(task, "loopback0", device, controller_device, None)
                    .await
            })
            .unwrap()
            .0
            .join()
            .await
            .unwrap();

        let mut file = File::open(
            virtual_file_system,
            task,
            "/devices/network/loopback0",
            AccessFlags::Write.into(),
        )
        .await
        .unwrap();

        file.control(
            ADD_IP_ADDRESS,
            &IpCidrAbi::from(IpCidr::new(Ipv4Addr::new(127, 0, 0, 1).into(), 8)),
        )
        .await
        .unwrap();
        file.control(
            ADD_IP_ADDRESS,
            &IpCidrAbi::from(IpCidr::new(Ipv4Addr::new(127, 0, 0, 2).into(), 8)),
        )
        .await
        .unwrap();

        file.close(virtual_file_system).await.unwrap();

        network_manager
    }

    /// A loopback link that drops each packet while the flag is set.
    #[cfg(feature = "mqtt")]
    struct LossyLoopback {
        device: smoltcp::phy::FaultInjector<smoltcp::phy::Loopback>,
        lost: &'static portable_atomic::AtomicBool,
    }

    #[cfg(feature = "mqtt")]
    impl LossyLoopback {
        fn update(&mut self) {
            let lost = self.lost.load(core::sync::atomic::Ordering::Relaxed);
            self.device.set_drop_chance(if lost { 100 } else { 0 });
        }
    }

    #[cfg(feature = "mqtt")]
    impl smoltcp::phy::Device for LossyLoopback {
        type RxToken<'a> =
            <smoltcp::phy::FaultInjector<smoltcp::phy::Loopback> as smoltcp::phy::Device>::RxToken<
                'a,
            >;
        type TxToken<'a> =
            <smoltcp::phy::FaultInjector<smoltcp::phy::Loopback> as smoltcp::phy::Device>::TxToken<
                'a,
            >;

        fn capabilities(&self) -> smoltcp::phy::DeviceCapabilities {
            self.device.capabilities()
        }

        fn receive(
            &mut self,
            now: smoltcp::time::Instant,
        ) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
            self.update();
            self.device.receive(now)
        }

        fn transmit(&mut self, now: smoltcp::time::Instant) -> Option<Self::TxToken<'_>> {
            self.update();
            self.device.transmit(now)
        }
    }

    /// A second manager whose only interface is `device`, named `name`, with
    /// `prefixes`. Each test needs its own name.
    pub(crate) async fn second_manager(
        name: &'static str,
        device: impl smoltcp::phy::Device + Send + 'static,
        prefixes: &[IpCidr],
    ) -> &'static crate::Manager {
        initialize().await;
        let (task_manager, virtual_file_system, time_manager, random_device) =
            crate::test_manager().test_parts();
        let network_manager: &'static crate::Manager = Box::leak(Box::new(crate::Manager::new(
            task_manager,
            virtual_file_system,
            time_manager,
            random_device,
        )));
        let spawner = task::test_executor::new_thread_executor(task_manager).await;
        let task = task::Manager::ROOT_TASK_IDENTIFIER;

        task_manager
            .spawn_send(task, "Mount second", Some(spawner), move |_| async move {
                let (_, controller_device) = crate::create_loopback_device();
                network_manager
                    .mount_interface(task, name, device, controller_device, None)
                    .await
            })
            .unwrap()
            .0
            .join()
            .await
            .unwrap();

        let path = alloc::format!("/devices/network/{name}");
        let mut file = File::open(
            virtual_file_system,
            task,
            path.as_str(),
            AccessFlags::Write.into(),
        )
        .await
        .unwrap();
        for prefix in prefixes {
            file.control(ADD_IP_ADDRESS, &IpCidrAbi::from(*prefix))
                .await
                .unwrap();
        }
        file.close(virtual_file_system).await.unwrap();

        network_manager
    }

    /// A second manager whose only interface is a loopback link that a test can lose.
    /// Call it from one test only.
    #[cfg(feature = "mqtt")]
    pub(crate) async fn initialize_lossy() -> (
        &'static crate::Manager,
        &'static portable_atomic::AtomicBool,
    ) {
        let lost: &'static portable_atomic::AtomicBool =
            Box::leak(Box::new(portable_atomic::AtomicBool::new(false)));
        let device = LossyLoopback {
            device: smoltcp::phy::FaultInjector::new(
                smoltcp::phy::Loopback::new(smoltcp::phy::Medium::Ip),
                1,
            ),
            lost,
        };
        let prefixes = [IpCidr::new(Ipv4Addr::new(127, 0, 0, 1).into(), 8)];

        (second_manager("lossy0", device, &prefixes).await, lost)
    }

    #[task::test]
    async fn a_failed_mount_leaves_no_runner() {
        let network = initialize().await;
        let manager = task_manager();
        let spawner = task::test_executor::new_thread_executor(manager).await;
        let root = task::Manager::ROOT_TASK_IDENTIFIER;
        let (result, children) = manager
            .spawn_send(
                root,
                "Failed mount",
                Some(spawner),
                move |task| async move {
                    let (device, controller) = crate::create_loopback_device();
                    // The parent directory does not exist, so the device node
                    // cannot be mounted.
                    let result = network
                        .mount_interface(task, "missing/interface", device, controller, None)
                        .await;
                    (result, manager.get_children(task).unwrap().len())
                },
            )
            .unwrap()
            .0
            .join()
            .await;
        assert!(result.is_err());
        assert_eq!(children, 0);
    }

    /// The mode of the node selects who changes an interface, and the directory
    /// selects the services that reach it.
    #[task::test]
    async fn only_the_group_of_the_node_changes_an_interface() {
        use io_error::Kind::{BadDescriptor, PermissionDenied};
        use users::{
            GroupIdentifier, UserIdentifier,
            names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
        };

        let files = initialize().await.virtual_file_system();
        let tasks = task_manager();
        let member = UserIdentifier::new(1000);
        let user = UserIdentifier::new(1001);
        let client = UserIdentifier::SERVICE_MINIMUM;
        let offline = UserIdentifier::new(client.as_u16() + 1);
        let users = files.users_manager();
        for (identifier, name) in [(member, "member"), (user, "user")] {
            users
                .add_user(identifier, name, GroupIdentifier::ROOT, "/")
                .unwrap();
        }
        users
            .add_group(SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME, &[member])
            .unwrap();
        for (identifier, name) in [(client, "client.test"), (offline, "offline.test")] {
            users.register_service(identifier, name, "/").unwrap();
        }
        users.add_network_client(client).unwrap();

        let spawner = task::test_executor::new_thread_executor(tasks).await;
        tasks
            .spawn_send(
                task::Manager::ROOT_TASK_IDENTIFIER,
                "Interface access",
                Some(spawner),
                move |task| async move {
                    let path = "/devices/network/loopback0";
                    let node = files.get_statistics(&path).await.unwrap();
                    assert_eq!(node.user, UserIdentifier::ROOT);
                    assert_eq!(node.group, SUDO_GROUP_IDENTIFIER);
                    assert_eq!(node.permissions.as_u16(), 0o664);

                    let open = async |access: AccessFlags| {
                        File::open(files, task, path, access.into()).await
                    };
                    for reader in [user, client] {
                        tasks.set_user(task, reader).unwrap();
                        for access in [AccessFlags::Write, AccessFlags::READ_WRITE] {
                            assert_eq!(open(access).await.err(), Some(PermissionDenied));
                        }
                        let mut file = open(AccessFlags::Read).await.unwrap();
                        assert_eq!(file.control(GET_STATE, &()).await, Ok(1));
                        let result = file.control(SET_STATE, &1).await;
                        assert_eq!(result, Err(BadDescriptor));
                        file.close(files).await.unwrap();
                    }

                    tasks.set_user(task, offline).unwrap();
                    let result = open(AccessFlags::Read).await;
                    assert_eq!(result.err(), Some(PermissionDenied));

                    tasks.set_user(task, member).unwrap();
                    let mut file = open(AccessFlags::READ_WRITE).await.unwrap();
                    assert_eq!(file.control(GET_STATE, &()).await, Ok(1));
                    assert_eq!(file.control(SET_STATE, &1).await, Ok(()));
                    file.close(files).await.unwrap();
                },
            )
            .unwrap()
            .0
            .join()
            .await;
    }

    pub(crate) fn task_manager() -> &'static task::Manager {
        crate::tests::TEST_TASK_MANAGER
            .try_get()
            .expect("Network test task manager not initialized")
    }
}

#[cfg(feature = "transport_layer_security")]
pub mod tls;
