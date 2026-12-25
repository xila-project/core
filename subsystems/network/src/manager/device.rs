use crate::{
    ADD_DNS_SERVER, ADD_IP_ADDRESS, ADD_ROUTE, GET_DHCP_STATE, GET_DNS_SERVER,
    GET_DNS_SERVER_COUNT, GET_HARDWARE_ADDRESS, GET_IP_ADDRESS, GET_IP_ADDRESS_COUNT,
    GET_MAXIMUM_BURST_SIZE, GET_MAXIMUM_TRANSMISSION_UNIT, GET_ROUTE, GET_ROUTE_COUNT, GET_STATE,
    IS_LINK_UP, IpAddress, IpAddressAbi, IpCidr, IpCidrAbi, MacAddress, OptionalUsizeAbi,
    REMOVE_DNS_SERVER, REMOVE_IP_ADDRESS, REMOVE_ROUTE, Route, RouteAbi, SET_DHCP_STATE,
    SET_HARDWARE_ADDRESS, SET_STATE, manager::stack::Stack,
};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations,
};
use io_error::{Kind, Result};
use shared::{AnyByLayout, poll_pin_ready};

#[repr(transparent)]
pub(crate) struct NetworkDevice {
    stack: Stack,
}

impl NetworkDevice {
    pub(crate) fn new(stack: Stack) -> NetworkDevice {
        NetworkDevice { stack }
    }
}

/// A refused value stays `InvalidArgument`. Each other failure to add an entry
/// is `InputOutput`.
fn add_error(error: Kind) -> Kind {
    match error {
        Kind::InvalidArgument => error,
        _ => Kind::InputOutput,
    }
}

impl DirectBaseOperations for NetworkDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &mut [u8],
        _: file_system::Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &[u8],
        _: file_system::Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn control(
        &self,
        cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> core::task::Poll<Result<()>> {
        // The interface runner and the sockets hold the stack lock for short
        // synchronous sections. Wait for it: a blocking caller must not fail
        // because of this. A synchronous caller probes once and gets
        // `WouldBlock`.
        let mut stack = poll_pin_ready!(self.stack.lock(), cx);

        #[cfg(feature = "persistent_configuration")]
        if command == crate::GET_SAVE_RESULT::IDENTIFIER {
            return stack.persistence.poll_result(cx);
        }

        file_system::ready(|| {
            match command {
                SET_STATE::IDENTIFIER => {
                    let state = SET_STATE::cast_input(input)?;
                    let state = bool::try_from(*state).map_err(|_| Kind::InvalidArgument)?;
                    stack.set_state(state);
                    self.stack.wake_runner();
                }
                GET_STATE::IDENTIFIER => {
                    let state: &mut u8 = GET_STATE::cast_output(output)?;
                    *state = stack.get_state() as u8;
                }
                IS_LINK_UP::IDENTIFIER => {
                    let is_up: &mut u8 = IS_LINK_UP::cast_output(output)?;
                    *is_up = stack.is_link_up() as u8;
                }
                GET_HARDWARE_ADDRESS::IDENTIFIER => {
                    let hardware_address: &mut MacAddress =
                        GET_HARDWARE_ADDRESS::cast_output(output)?;
                    hardware_address.copy_from_slice(&stack.require_ethernet_frames()?.0);
                }
                SET_HARDWARE_ADDRESS::IDENTIFIER => {
                    let hardware_address: &MacAddress = SET_HARDWARE_ADDRESS::cast_input(input)?;
                    stack.set_hardware_address(hardware_address)?;
                }
                GET_MAXIMUM_TRANSMISSION_UNIT::IDENTIFIER => {
                    let mtu: &mut usize = GET_MAXIMUM_TRANSMISSION_UNIT::cast_output(output)?;
                    *mtu = stack.get_maximum_transmission_unit();
                }
                GET_MAXIMUM_BURST_SIZE::IDENTIFIER => {
                    let maximum_burst_size: &mut OptionalUsizeAbi =
                        GET_MAXIMUM_BURST_SIZE::cast_output(output)?;
                    *maximum_burst_size = OptionalUsizeAbi::from(stack.get_maximum_burst_size());
                }
                GET_IP_ADDRESS_COUNT::IDENTIFIER => {
                    let ip_address_count: &mut usize = GET_IP_ADDRESS_COUNT::cast_output(output)?;
                    *ip_address_count = stack.get_ip_addresses_count();
                }
                GET_IP_ADDRESS::IDENTIFIER => {
                    let (input, output) = GET_IP_ADDRESS::cast(input, output)?;
                    *output =
                        IpCidrAbi::from(stack.get_ip_address(*input).ok_or(Kind::InvalidArgument)?);
                }
                ADD_IP_ADDRESS::IDENTIFIER => {
                    let indexed = IpCidr::try_from(*ADD_IP_ADDRESS::cast_input(input)?)?;
                    stack.add_ip_address(indexed).map_err(add_error)?;
                }
                REMOVE_IP_ADDRESS::IDENTIFIER => {
                    let ip_address_index: &usize = REMOVE_IP_ADDRESS::cast_input(input)?;
                    #[cfg(feature = "persistent_configuration")]
                    stack.remove_configured_address(*ip_address_index);
                    #[cfg(not(feature = "persistent_configuration"))]
                    stack.remove_ip_address(*ip_address_index);
                }
                GET_ROUTE_COUNT::IDENTIFIER => {
                    let route_count: &mut usize = GET_ROUTE_COUNT::cast_output(output)?;
                    *route_count = stack.get_route_count();
                }
                GET_ROUTE::IDENTIFIER => {
                    let (input, output) = GET_ROUTE::cast(input, output)?;
                    *output = RouteAbi::from(stack.get_route(*input).ok_or(Kind::InvalidArgument)?);
                }
                ADD_ROUTE::IDENTIFIER => {
                    let route = Route::try_from(*ADD_ROUTE::cast_input(input)?)?;
                    stack.add_route(route).map_err(add_error)?;
                }
                REMOVE_ROUTE::IDENTIFIER => {
                    let route_index: &usize = REMOVE_ROUTE::cast_input(input)?;
                    stack.remove_route(*route_index);
                }
                GET_DNS_SERVER_COUNT::IDENTIFIER => {
                    let dns_server_count: &mut usize = GET_DNS_SERVER_COUNT::cast_output(output)?;
                    *dns_server_count = stack.get_dns_servers_count();
                }
                GET_DNS_SERVER::IDENTIFIER => {
                    let (input, output) = GET_DNS_SERVER::cast(input, output)?;

                    *output = IpAddressAbi::from(
                        stack.get_dns_server(*input).ok_or(Kind::InvalidArgument)?,
                    );
                }
                ADD_DNS_SERVER::IDENTIFIER => {
                    let dns_server = IpAddress::try_from(*ADD_DNS_SERVER::cast_input(input)?)?;
                    stack
                        .add_dns_server(dns_server)
                        .map_err(|_| Kind::InputOutput)?;
                }
                REMOVE_DNS_SERVER::IDENTIFIER => {
                    let index: &usize = REMOVE_DNS_SERVER::cast_input(input)?;
                    stack.remove_dns_server(*index);
                }
                SET_DHCP_STATE::IDENTIFIER => {
                    let dhcp_enabled = SET_DHCP_STATE::cast_input(input)?;
                    let dhcp_enabled =
                        bool::try_from(*dhcp_enabled).map_err(|_| Kind::InvalidArgument)?;
                    stack.set_dhcp_state(dhcp_enabled)?;
                }
                GET_DHCP_STATE::IDENTIFIER => {
                    let dhcp_enabled: &mut u8 = GET_DHCP_STATE::cast_output(output)?;
                    *dhcp_enabled = stack.get_dhcp_state() as u8;
                }
                #[cfg(feature = "persistent_configuration")]
                crate::SAVE_CONFIGURATION::IDENTIFIER => {
                    stack.request_save()?;
                    self.stack.wake_runner();
                }
                command => {
                    stack.controller.control_sync(command, input, output)?;
                }
            }

            Ok(())
        })
    }
}

impl MountOperations for NetworkDevice {}

impl DirectCharacterDevice for NetworkDevice {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{create_loopback_device, manager::stack::StackInner};
    use alloc::boxed::Box;
    use core::task::{Context, Poll, Waker};
    use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
    use file_system::DirectBaseOperations;
    use portable_atomic_util::Arc;

    fn test_network_device() -> NetworkDevice {
        let clock = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let (mut packets, controller) = create_loopback_device();
        let inner = StackInner::new(
            "test0",
            &mut packets,
            controller,
            1,
            smoltcp::time::Instant::from_millis(0),
            clock,
        );
        let wake_signal: Arc<Signal<CriticalSectionRawMutex, ()>> = Arc::new(Signal::new());
        NetworkDevice::new(Stack::new(inner, wake_signal))
    }

    fn control(
        device: &NetworkDevice,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        device.control_sync(command, input, output)
    }

    #[test]
    #[allow(
        clippy::disallowed_types,
        reason = "host-only unit tests use std atomics"
    )]
    fn control_waits_for_the_stack_lock() {
        use alloc::{sync::Arc, task::Wake};
        use core::sync::atomic::{AtomicBool, Ordering};

        struct WakeFlag(AtomicBool);
        impl Wake for WakeFlag {
            fn wake(self: Arc<Self>) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let woken = Arc::new(WakeFlag(AtomicBool::new(false)));
        let waker = Waker::from(woken.clone());
        let mut cx = Context::from_waker(&waker);

        let device = test_network_device();
        let mut output = 0u8;
        let guard = embassy_futures::block_on(device.stack.lock());

        // A synchronous caller cannot wait.
        assert_eq!(
            control(
                &device,
                GET_STATE::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut output),
            ),
            Err(Kind::WouldBlock)
        );
        // Register the waker of the blocking caller last: the synchronous
        // probe registers its own waker, which wakes the previous one.
        assert_eq!(
            device.control(
                &mut cx,
                GET_STATE::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut output),
            ),
            Poll::Pending
        );
        assert!(!woken.0.load(Ordering::Relaxed));

        drop(guard);
        assert!(woken.0.load(Ordering::Relaxed));
        assert_eq!(
            device.control(
                &mut cx,
                GET_STATE::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut output),
            ),
            Poll::Ready(Ok(()))
        );
        assert_eq!(output, 1);
    }

    #[test]
    #[allow(
        clippy::disallowed_types,
        reason = "host-only unit tests use std atomics"
    )]
    fn control_commands_wait_for_the_stack_lock() {
        use alloc::{sync::Arc, task::Wake, vec::Vec};
        use core::sync::atomic::{AtomicBool, Ordering};

        struct WakeFlag(AtomicBool);
        impl Wake for WakeFlag {
            fn wake(self: Arc<Self>) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let woken = Arc::new(WakeFlag(AtomicBool::new(false)));
        let waker = Waker::from(woken.clone());
        let mut cx = Context::from_waker(&waker);

        let device = test_network_device();

        let enable = 1u8;
        let hardware_address = [0x02, 0x00, 0x00, 0x00, 0x00, 0x42];
        let dhcp_enable = 1u8;
        let ip_address = IpCidrAbi::from(IpCidr::new_ipv4([192, 168, 1, 10], 24));
        let route = RouteAbi::from(Route::new_default_ipv4([192, 168, 1, 1]));
        let dns_server = IpAddressAbi::from(IpAddress::new_ipv4([8, 8, 8, 8]));
        let index = 0usize;

        let mut state_output = 0u8;
        let mut link_up_output = 0u8;
        let mut hardware_address_output = [0u8; 6];
        let mut mtu_output = 0usize;
        let mut burst_size_output = OptionalUsizeAbi::default();
        let mut ip_address_count_output = 0usize;
        let mut ip_address_output = IpCidrAbi::default();
        let mut route_count_output = 0usize;
        let mut route_output = RouteAbi::default();
        let mut dns_server_count_output = 0usize;
        let mut dns_server_output = IpAddressAbi::default();
        let mut dhcp_state_output = 0u8;
        let mut kind_output = 0u8;

        // Every control command, in an order that makes each of them succeed:
        // the additions run before the indexed reads, the removals run last.
        let mut calls: Vec<(ControlCommandIdentifier, &AnyByLayout, &mut AnyByLayout)> = alloc::vec![
            (
                SET_STATE::IDENTIFIER,
                AnyByLayout::from(&enable),
                AnyByLayout::NONE,
            ),
            (
                SET_HARDWARE_ADDRESS::IDENTIFIER,
                AnyByLayout::from(&hardware_address),
                AnyByLayout::NONE,
            ),
            (
                SET_DHCP_STATE::IDENTIFIER,
                AnyByLayout::from(&dhcp_enable),
                AnyByLayout::NONE,
            ),
            (
                ADD_IP_ADDRESS::IDENTIFIER,
                AnyByLayout::from(&ip_address),
                AnyByLayout::NONE,
            ),
            (
                ADD_ROUTE::IDENTIFIER,
                AnyByLayout::from(&route),
                AnyByLayout::NONE,
            ),
            (
                ADD_DNS_SERVER::IDENTIFIER,
                AnyByLayout::from(&dns_server),
                AnyByLayout::NONE,
            ),
            (
                GET_STATE::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut state_output),
            ),
            (
                IS_LINK_UP::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut link_up_output),
            ),
            (
                GET_HARDWARE_ADDRESS::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut hardware_address_output),
            ),
            (
                GET_MAXIMUM_TRANSMISSION_UNIT::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut mtu_output),
            ),
            (
                GET_MAXIMUM_BURST_SIZE::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut burst_size_output),
            ),
            (
                GET_IP_ADDRESS_COUNT::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut ip_address_count_output),
            ),
            (
                GET_IP_ADDRESS::IDENTIFIER,
                AnyByLayout::from(&index),
                AnyByLayout::from_mutable(&mut ip_address_output),
            ),
            (
                GET_ROUTE_COUNT::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut route_count_output),
            ),
            (
                GET_ROUTE::IDENTIFIER,
                AnyByLayout::from(&index),
                AnyByLayout::from_mutable(&mut route_output),
            ),
            (
                GET_DNS_SERVER_COUNT::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut dns_server_count_output),
            ),
            (
                GET_DNS_SERVER::IDENTIFIER,
                AnyByLayout::from(&index),
                AnyByLayout::from_mutable(&mut dns_server_output),
            ),
            (
                GET_DHCP_STATE::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut dhcp_state_output),
            ),
            (
                crate::GET_KIND::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut kind_output),
            ),
            (
                REMOVE_IP_ADDRESS::IDENTIFIER,
                AnyByLayout::from(&index),
                AnyByLayout::NONE,
            ),
            (
                REMOVE_ROUTE::IDENTIFIER,
                AnyByLayout::from(&index),
                AnyByLayout::NONE,
            ),
            (
                REMOVE_DNS_SERVER::IDENTIFIER,
                AnyByLayout::from(&index),
                AnyByLayout::NONE,
            ),
        ];

        let guard = embassy_futures::block_on(device.stack.lock());

        // A synchronous caller probes once and gets `WouldBlock`.
        let mut probe_output = 0u8;
        assert_eq!(
            control(
                &device,
                crate::GET_KIND::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut probe_output),
            ),
            Err(Kind::WouldBlock)
        );

        // A blocking caller waits for the lock on every command.
        for (command, input, output) in calls.iter_mut() {
            assert_eq!(
                device.control(&mut cx, *command, input, output),
                Poll::Pending
            );
        }

        drop(guard);
        assert!(woken.0.load(Ordering::Relaxed));

        for (command, input, output) in calls.into_iter() {
            assert_eq!(
                device.control(&mut cx, command, input, output),
                Poll::Ready(Ok(()))
            );
        }

        // The commands really ran: the reads report what the writes installed.
        assert_eq!(state_output, 1);
        assert_eq!(link_up_output, 1);
        assert_eq!(hardware_address_output, hardware_address);
        // The loopback driver reports its own capabilities.
        assert_eq!(mtu_output, 65535);
        assert_eq!(Option::<usize>::try_from(burst_size_output).unwrap(), None);
        assert_eq!(ip_address_count_output, 1);
        assert_eq!(ip_address_output, ip_address);
        assert_eq!(route_count_output, 1);
        assert_eq!(route_output, route);
        assert_eq!(dns_server_count_output, 1);
        assert_eq!(dns_server_output, dns_server);
        assert_eq!(dhcp_state_output, 1);
        assert_eq!(kind_output, crate::InterfaceKind::Unknown as u8);
    }

    #[test]
    fn commands_reach_the_controller_driver() {
        let device = test_network_device();

        // The loopback controller answers GET_KIND with its interface kind.
        let mut kind = 0u8;
        assert_eq!(
            control(
                &device,
                crate::GET_KIND::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut kind),
            ),
            Ok(())
        );
        assert_eq!(kind, crate::InterfaceKind::Unknown as u8);

        // A command the manager does not handle is passed on to the driver,
        // and the driver's error comes back.
        let unknown = ControlCommandIdentifier::new_read::<u8, u8>(device::kind::NETWORK, 200);
        assert_eq!(
            control(
                &device,
                unknown,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut kind),
            ),
            Err(Kind::Unsupported)
        );
    }

    #[test]
    fn set_state_rejects_an_invalid_flag_byte() {
        let device = test_network_device();
        let invalid = 2u8;
        assert_eq!(
            control(
                &device,
                SET_STATE::IDENTIFIER,
                AnyByLayout::from(&invalid),
                AnyByLayout::NONE
            ),
            Err(Kind::InvalidArgument)
        );
        let valid = 1u8;
        assert!(
            control(
                &device,
                SET_STATE::IDENTIFIER,
                AnyByLayout::from(&valid),
                AnyByLayout::NONE
            )
            .is_ok()
        );
    }

    #[test]
    fn set_dhcp_state_rejects_an_invalid_flag_byte() {
        let device = test_network_device();
        let invalid = 7u8;
        assert_eq!(
            control(
                &device,
                SET_DHCP_STATE::IDENTIFIER,
                AnyByLayout::from(&invalid),
                AnyByLayout::NONE
            ),
            Err(Kind::InvalidArgument)
        );
    }

    #[test]
    fn state_outputs_are_valid_flag_bytes() {
        let device = test_network_device();
        for command in [
            GET_STATE::IDENTIFIER,
            IS_LINK_UP::IDENTIFIER,
            GET_DHCP_STATE::IDENTIFIER,
        ] {
            let mut output = 2u8;
            control(
                &device,
                command,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut output),
            )
            .unwrap();
            assert!(bool::try_from(output).is_ok(), "invalid flag byte {output}");
        }
    }

    #[test]
    fn maximum_burst_size_output_converts_back() {
        let device = test_network_device();
        let mut output = OptionalUsizeAbi::default();
        control(
            &device,
            GET_MAXIMUM_BURST_SIZE::IDENTIFIER,
            AnyByLayout::from(&()),
            AnyByLayout::from_mutable(&mut output),
        )
        .unwrap();
        let _: Option<usize> = output.try_into().unwrap();
    }

    #[test]
    fn add_route_rejects_an_unknown_address_family() {
        let device = test_network_device();
        let mut route = RouteAbi::default();
        route.via_router.family = 7;
        assert_eq!(
            control(
                &device,
                ADD_ROUTE::IDENTIFIER,
                AnyByLayout::from(&route),
                AnyByLayout::NONE
            ),
            Err(Kind::InvalidArgument)
        );
    }

    #[test]
    fn add_dns_server_rejects_an_unknown_address_family() {
        let device = test_network_device();
        let dns_server = IpAddressAbi {
            family: 9,
            address: [0; 16],
        };
        assert_eq!(
            control(
                &device,
                ADD_DNS_SERVER::IDENTIFIER,
                AnyByLayout::from(&dns_server),
                AnyByLayout::NONE
            ),
            Err(Kind::InvalidArgument)
        );
    }

    #[test]
    fn add_ip_address_rejects_an_invalid_cidr() {
        let device = test_network_device();
        // Unknown family.
        let unknown_family = IpCidrAbi {
            family: 3,
            address: [0; 16],
            prefix_length: 24,
            reserved: [0; 3],
        };
        assert_eq!(
            control(
                &device,
                ADD_IP_ADDRESS::IDENTIFIER,
                AnyByLayout::from(&unknown_family),
                AnyByLayout::NONE
            ),
            Err(Kind::InvalidArgument)
        );
        // IPv4 prefix longer than 32 bits.
        let too_long = IpCidrAbi {
            family: 0,
            prefix_length: 200,
            ..IpCidrAbi::default()
        };
        assert_eq!(
            control(
                &device,
                ADD_IP_ADDRESS::IDENTIFIER,
                AnyByLayout::from(&too_long),
                AnyByLayout::NONE
            ),
            Err(Kind::InvalidArgument)
        );
    }

    #[test]
    fn route_and_address_outputs_convert_back() {
        let device = test_network_device();
        let index = 0usize;
        let mut output = RouteAbi::default();
        if control(
            &device,
            GET_ROUTE::IDENTIFIER,
            AnyByLayout::from(&index),
            AnyByLayout::from_mutable(&mut output),
        )
        .is_ok()
        {
            let _: Route = output.try_into().unwrap();
        }
        let mut address_output = IpAddressAbi::default();
        if control(
            &device,
            GET_DNS_SERVER::IDENTIFIER,
            AnyByLayout::from(&index),
            AnyByLayout::from_mutable(&mut address_output),
        )
        .is_ok()
        {
            let _: IpAddress = address_output.try_into().unwrap();
        }
        let mut cidr_output = IpCidrAbi::default();
        if control(
            &device,
            GET_IP_ADDRESS::IDENTIFIER,
            AnyByLayout::from(&index),
            AnyByLayout::from_mutable(&mut cidr_output),
        )
        .is_ok()
        {
            let _: IpCidr = cidr_output.try_into().unwrap();
        }
    }

    /// The result of one command that writes a value.
    fn write_command<C: ControlCommand>(
        device: &NetworkDevice,
        _: C,
        input: &C::Input,
    ) -> Result<()> {
        control(
            device,
            C::IDENTIFIER,
            AnyByLayout::from(input),
            AnyByLayout::from_mutable(&mut ()),
        )
    }

    fn add_address(device: &NetworkDevice, address: IpAddress) -> Result<()> {
        let address = match address {
            IpAddress::IPv4(address) => IpCidr::new_ipv4(address.into_inner(), 24),
            address @ IpAddress::IPv6(_) => {
                let IpAddressAbi { address, .. } = address.into();
                let mut segments = [0u16; 8];
                for (segment, bytes) in segments.iter_mut().zip(address.as_chunks::<2>().0) {
                    *segment = u16::from_be_bytes(*bytes);
                }
                IpCidr::new_ipv6(segments, 64)
            }
        };
        write_command(device, ADD_IP_ADDRESS, &IpCidrAbi::from(address))
    }

    #[test]
    fn a_multicast_address_is_refused() {
        let device = test_network_device();
        for address in [
            IpAddress::new_ipv4([224, 0, 0, 1]),
            IpAddress::new_ipv6([0xff02, 0, 0, 0, 0, 0, 0, 1]),
        ] {
            assert_eq!(add_address(&device, address), Err(Kind::InvalidArgument));
        }
    }

    #[test]
    fn the_broadcast_address_is_refused() {
        let device = test_network_device();
        assert_eq!(
            add_address(&device, IpAddress::new_ipv4([255; 4])),
            Err(Kind::InvalidArgument)
        );
    }

    #[test]
    fn only_the_ipv4_unspecified_address_is_accepted() {
        let device = test_network_device();
        assert_eq!(
            add_address(&device, IpAddress::new_ipv6([0; 8])),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(add_address(&device, IpAddress::new_ipv4([0; 4])), Ok(()));
    }

    #[test]
    fn a_gateway_that_is_not_unicast_is_refused() {
        let device = test_network_device();
        for gateway in [[0; 4], [224, 0, 0, 1], [255; 4]] {
            let route = RouteAbi::from(Route::new_default_ipv4(gateway));
            assert_eq!(
                write_command(&device, ADD_ROUTE, &route),
                Err(Kind::InvalidArgument)
            );
        }
    }

    #[test]
    fn a_hardware_address_that_is_not_unicast_is_refused() {
        let device = test_network_device();
        for address in [[0x01, 0, 0x5e, 0, 0, 1], [0xff; 6]] {
            assert_eq!(
                write_command(&device, SET_HARDWARE_ADDRESS, &address),
                Err(Kind::InvalidArgument)
            );
        }
    }

    #[test]
    fn an_interface_without_ethernet_frames_refuses_what_needs_them() {
        let clock = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let (_, controller) = create_loopback_device();
        let inner = StackInner::new(
            "test0",
            &mut smoltcp::phy::Loopback::new(smoltcp::phy::Medium::Ip),
            controller,
            1,
            smoltcp::time::Instant::from_millis(0),
            clock,
        );
        let wake_signal: Arc<Signal<CriticalSectionRawMutex, ()>> = Arc::new(Signal::new());
        let device = NetworkDevice::new(Stack::new(inner, wake_signal));

        assert_eq!(
            write_command(&device, SET_HARDWARE_ADDRESS, &[0x02, 0, 0, 0, 0, 1]),
            Err(Kind::Unsupported)
        );
        assert_eq!(
            write_command(&device, SET_DHCP_STATE, &1),
            Err(Kind::Unsupported)
        );
        assert_eq!(write_command(&device, SET_DHCP_STATE, &0), Ok(()));
        let mut address = MacAddress::default();
        assert_eq!(
            control(
                &device,
                GET_HARDWARE_ADDRESS::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut address),
            ),
            Err(Kind::Unsupported)
        );
    }
}
