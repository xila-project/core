use alloc::boxed::Box;
use core::task::{Context, Poll};

use file_system::{
    AccessFlags, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations,
};
use smoltcp::phy::{Loopback, Medium};
use virtual_file_system::File;

use super::*;
use crate::{
    ADD_DNS_SERVER, ADD_IP_ADDRESS, ADD_ROUTE, IpAddressAbi, IpCidrAbi, RouteAbi, tests::initialize,
};

const DRIVER_ADDRESS: MacAddress = [2, 0, 0, 0, 0, 9];

struct Ethernet;

impl DirectBaseOperations for Ethernet {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: file_system::Size) -> Poll<Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn write(&self, _: &mut Context<'_>, _: &[u8], _: file_system::Size) -> Poll<Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        file_system::ready(|| match command {
            GET_KIND::IDENTIFIER => {
                *GET_KIND::cast_output(output)? = InterfaceKind::Ethernet as u8;
                Ok(())
            }
            GET_HARDWARE_ADDRESS::IDENTIFIER => {
                *GET_HARDWARE_ADDRESS::cast_output(output)? = DRIVER_ADDRESS;
                Ok(())
            }
            _ => Err(Kind::Unsupported),
        })
    }
}

impl MountOperations for Ethernet {}

impl DirectCharacterDevice for Ethernet {}

fn stack(name: &str, controller: impl DirectCharacterDevice + 'static) -> StackInner {
    let clock = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    StackInner::new(
        name,
        &mut Loopback::new(Medium::Ethernet),
        controller,
        1,
        smoltcp::time::Instant::from_millis(0),
        clock,
    )
}

const STATIC: Configuration = Configuration::Static {
    address: [192, 168, 1, 2],
    prefix: 24,
    gateway: Some([192, 168, 1, 1]),
    name_server: Some([1, 1, 1, 1]),
};

#[test]
fn text_round_trip() {
    for configuration in [Configuration::Dhcp, STATIC] {
        let text = configuration.serialize();
        assert!(text.len() <= MAXIMUM_SIZE);
        assert_eq!(Configuration::parse(&text), Ok(configuration));
    }
}

#[test]
fn damaged_text_is_rejected_as_a_whole() {
    for text in [
        "",
        "{}",
        r#"{"dhcp":false}"#,
        r#"{"dhcp":false,"address":"192.168.1.2"}"#,
        r#"{"dhcp":false,"address":"192.168.1.2","prefix":33}"#,
        r#"{"dhcp":false,"address":"224.0.0.1","prefix":24}"#,
        r#"{"dhcp":false,"address":"192.168.1.2","prefix":24,"gateway":"router"}"#,
    ] {
        assert_eq!(Configuration::parse(text), Err(Kind::InvalidData), "{text}");
    }
}

#[test]
fn an_applied_configuration_is_the_present_one() {
    let mut stack = stack("test0", Ethernet);
    stack.apply(&STATIC).unwrap();
    assert_eq!(stack.present_configuration(), Ok(STATIC));
}

#[test]
fn the_gateway_and_the_name_server_go_with_the_address() {
    let mut stack = stack("test0", Ethernet);
    stack.apply(&STATIC).unwrap();
    stack.remove_configured_address(0);
    assert_eq!(stack.get_route_count(), 0);
    assert_eq!(stack.get_dns_servers_count(), 0);
}

#[test]
fn an_interface_of_another_kind_has_no_stored_configuration() {
    let (_, controller) = crate::create_loopback_device();
    let mut stack = stack("test0", controller);
    assert_eq!(stack.stored_configuration(), Err(Kind::Unsupported));
}

#[task::test]
async fn a_saved_configuration_is_applied_at_the_next_mount() {
    let network = initialize().await;
    let virtual_file_system = network.virtual_file_system;
    let root = task::Manager::ROOT_TASK_IDENTIFIER;
    let spawner = task::test_executor::new_thread_executor(network.task_manager).await;
    network
        .task_manager
        .spawn_send(
            root,
            "Mount stored",
            Some(spawner),
            move |task| async move {
                network
                    .mount_interface(
                        task,
                        "stored0",
                        Loopback::new(Medium::Ethernet),
                        Ethernet,
                        None,
                    )
                    .await
            },
        )
        .unwrap()
        .0
        .join()
        .await
        .unwrap();

    let mut file = File::open(
        virtual_file_system,
        root,
        "/devices/network/stored0",
        AccessFlags::Write.into(),
    )
    .await
    .unwrap();
    file.control(crate::SET_DHCP_STATE, &0).await.unwrap();
    let address = IpCidrAbi::from(crate::IpCidr::new(Ipv4Addr::new(192, 168, 1, 2).into(), 24));
    file.control(ADD_IP_ADDRESS, &address).await.unwrap();
    let gateway = RouteAbi::from(Route::new_default_ipv4([192, 168, 1, 1]));
    file.control(ADD_ROUTE, &gateway).await.unwrap();
    let server = IpAddressAbi::from(core::net::IpAddr::from([1, 1, 1, 1]));
    file.control(ADD_DNS_SERVER, &server).await.unwrap();
    file.close(virtual_file_system).await.unwrap();

    network.save_configuration(root, "stored0").await.unwrap();
    assert_eq!(
        network.save_configuration(root, "absent0").await,
        Err(Kind::DeviceUnavailable)
    );

    let mut next = stack("stored0", Ethernet);
    restore(&mut next, virtual_file_system, root).await;
    assert_eq!(next.present_configuration(), Ok(STATIC));
    assert_eq!(next.require_ethernet_frames().unwrap().0, DRIVER_ADDRESS);

    configuration_file::replace_text(virtual_file_system, root, &path("stored0"), "damaged")
        .await
        .unwrap();
    let mut next = stack("stored0", Ethernet);
    restore(&mut next, virtual_file_system, root).await;
    assert_eq!(next.present_configuration(), Ok(Configuration::Dhcp));
}

#[test]
fn a_value_that_the_mount_rejects_is_not_saved() {
    let mut stack = stack("test0", Ethernet);
    stack.apply(&STATIC).unwrap();
    stack.remove_dns_server(0);
    stack.add_dns_server(Ipv4Addr::UNSPECIFIED.into()).unwrap();
    assert_eq!(stack.stored_configuration(), Err(Kind::InvalidData));
}

#[task::test]
async fn only_root_can_save() {
    let network = initialize().await;
    let spawner = task::test_executor::new_thread_executor(network.task_manager).await;
    let result = network
        .task_manager
        .spawn_send(
            task::Manager::ROOT_TASK_IDENTIFIER,
            "Save as a user",
            Some(spawner),
            move |task| async move {
                network
                    .task_manager
                    .set_user(task, users::UserIdentifier::new(1000))
                    .unwrap();
                network.save_configuration(task, "loopback0").await
            },
        )
        .unwrap()
        .0
        .join()
        .await;
    assert_eq!(result, Err(Kind::OperationNotPermitted));
}
