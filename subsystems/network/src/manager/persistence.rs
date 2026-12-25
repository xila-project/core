//! The stored configuration of one interface (decision record 0421).
//!
//! `Manager::save_configuration` writes the present configuration to
//! `/configuration/system/network-<name>.json`, which only root can write.
//! The mount of the interface applies the file.

use alloc::{
    format,
    string::{String, ToString},
};
use core::net::Ipv4Addr;
use file_system::{
    AccessFlags, ControlCommand, CreateFlags, DirectSynchronousOperations, Flags, Permission,
    Permissions, Special,
};
use io_error::{Kind, Result};
use miniserde::{Deserialize, Serialize, json};
use shared::AnyByLayout;
use smoltcp::wire;
use task::TaskIdentifier;
use users::UserIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

use super::{Manager, stack::StackInner};
use crate::{
    GET_HARDWARE_ADDRESS, GET_KIND, InterfaceKind, IpAddress, IpCidr, MacAddress, Route,
    configuration_file,
};

/// The largest file is shorter than 160 bytes.
const MAXIMUM_SIZE: usize = 256;

/// The content of the file. A static configuration is one IPv4 address, at
/// most one default gateway and at most one name server.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Document {
    dhcp: bool,
    address: Option<String>,
    prefix: Option<u8>,
    gateway: Option<String>,
    name_server: Option<String>,
}

#[derive(Debug, PartialEq)]
enum Configuration {
    Dhcp,
    Static {
        address: [u8; 4],
        prefix: u8,
        gateway: Option<[u8; 4]>,
        name_server: Option<[u8; 4]>,
    },
}

impl Configuration {
    fn serialize(&self) -> String {
        let text = |address: [u8; 4]| Ipv4Addr::from(address).to_string();
        json::to_string(&match *self {
            Self::Dhcp => Document {
                dhcp: true,
                address: None,
                prefix: None,
                gateway: None,
                name_server: None,
            },
            Self::Static {
                address,
                prefix,
                gateway,
                name_server,
            } => Document {
                dhcp: false,
                address: Some(text(address)),
                prefix: Some(prefix),
                gateway: gateway.map(text),
                name_server: name_server.map(text),
            },
        })
    }

    /// Return `InvalidData` for text that the stack cannot apply as a whole.
    /// Each address must be unicast, as for the network commands.
    fn parse(text: &str) -> Result<Self> {
        let unicast = |text: &str| {
            text.parse::<Ipv4Addr>()
                .ok()
                .filter(|address| wire::IpAddress::Ipv4(*address).is_unicast())
                .map(|address| address.octets())
                .ok_or(Kind::InvalidData)
        };

        if !shared::json::has_supported_nesting(text) {
            return Err(Kind::InvalidData);
        }
        let document: Document = json::from_str(text).map_err(|_| Kind::InvalidData)?;
        if document.dhcp {
            return Ok(Self::Dhcp);
        }
        Ok(Self::Static {
            address: unicast(document.address.as_deref().ok_or(Kind::InvalidData)?)?,
            prefix: document
                .prefix
                .filter(|prefix| *prefix <= 32)
                .ok_or(Kind::InvalidData)?,
            gateway: document.gateway.as_deref().map(unicast).transpose()?,
            name_server: document.name_server.as_deref().map(unicast).transpose()?,
        })
    }
}

impl StackInner {
    /// Only an Ethernet or a Wi-Fi interface has a stored configuration.
    fn has_stored_configuration(&mut self) -> bool {
        // A TUN device can report the Ethernet kind.
        if self.require_ethernet_frames().is_err() {
            return false;
        }
        let mut kind = 0u8;
        self.controller
            .control_sync(
                GET_KIND::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut kind),
            )
            .is_ok()
            && matches!(
                InterfaceKind::try_from(kind),
                Ok(InterfaceKind::Ethernet | InterfaceKind::WiFi)
            )
    }

    fn present_configuration(&mut self) -> Result<Configuration> {
        if self.get_dhcp_state() {
            return Ok(Configuration::Dhcp);
        }
        let (address, prefix) = self
            .interface
            .ip_addrs()
            .iter()
            .find_map(|cidr| match cidr {
                wire::IpCidr::Ipv4(cidr) => Some((cidr.address().octets(), cidr.prefix_len())),
                _ => None,
            })
            .ok_or(Kind::InvalidState)?;
        let mut gateway = None;
        self.interface.routes_mut().update(|routes| {
            gateway = routes.iter().find_map(|route| match route.via_router {
                wire::IpAddress::Ipv4(router) if route.cidr.prefix_len() == 0 => {
                    Some(router.octets())
                }
                _ => None,
            });
        });
        let name_server = self.dns_servers.iter().find_map(|server| match server {
            wire::IpAddress::Ipv4(server) => Some(server.octets()),
            _ => None,
        });
        Ok(Configuration::Static {
            address,
            prefix,
            gateway,
            name_server,
        })
    }

    /// The content of the file for the present configuration.
    fn stored_configuration(&mut self) -> Result<String> {
        if !self.has_stored_configuration() {
            return Err(Kind::Unsupported);
        }
        let text = self.present_configuration()?.serialize();
        // The mount must accept what the save writes.
        Configuration::parse(&text)?;
        Ok(text)
    }

    /// Use the hardware address of the driver, if it gives one, so that the
    /// first DHCP request does not leave with the default address.
    fn take_hardware_address(&mut self) {
        let mut address: MacAddress = [0; 6];
        let answered = self
            .controller
            .control_sync(
                GET_HARDWARE_ADDRESS::IDENTIFIER,
                AnyByLayout::from(&()),
                AnyByLayout::from_mutable(&mut address),
            )
            .is_ok();
        if answered && let Err(error) = self.set_hardware_address(&address) {
            log::warning!("network: the hardware address of the driver is not used: {error}");
        }
    }

    /// Remove an address, and with it the gateways that only its network
    /// reaches. With the last IPv4 address, each IPv4 route and name server
    /// goes too.
    pub(super) fn remove_configured_address(&mut self, index: usize) {
        let Some(removed) = self.remove_ip_address(index) else {
            return;
        };
        let removed = removed.into_smoltcp();
        let is_ipv4 = |address: &wire::IpCidr| matches!(address, wire::IpCidr::Ipv4(_));
        let last_ipv4 = is_ipv4(&removed) && !self.interface.ip_addrs().iter().any(is_ipv4);
        for index in (0..self.get_route_count()).rev() {
            let mut gateway = None;
            self.interface.routes_mut().update(|routes| {
                gateway = routes.get(index).map(|route| route.via_router);
            });
            if gateway.is_some_and(|gateway| {
                (last_ipv4 && matches!(gateway, wire::IpAddress::Ipv4(_)))
                    || (removed.contains_addr(&gateway)
                        && !self
                            .interface
                            .ip_addrs()
                            .iter()
                            .any(|address| address.contains_addr(&gateway)))
            }) {
                self.remove_route(index);
            }
        }
        if last_ipv4 {
            for index in (0..self.dns_servers.len()).rev() {
                if matches!(self.dns_servers[index], wire::IpAddress::Ipv4(_)) {
                    self.remove_dns_server(index);
                }
            }
        }
    }

    /// Apply a configuration to a new stack.
    fn apply(&mut self, configuration: &Configuration) -> Result<()> {
        match *configuration {
            Configuration::Dhcp => self.set_dhcp_state(true)?,
            Configuration::Static {
                address,
                prefix,
                gateway,
                name_server,
            } => {
                self.add_ip_address(IpCidr::new_ipv4(address, prefix))?;
                if let Some(gateway) = gateway {
                    self.add_route(Route::new_default_ipv4(gateway))?;
                }
                if let Some(server) = name_server {
                    self.add_dns_server(IpAddress::new_ipv4(server))?;
                }
            }
        }
        Ok(())
    }
}

fn path(name: &str) -> String {
    format!("/configuration/system/network-{name}.json")
}

/// Apply the stored configuration to a new stack. A missing or a damaged file
/// enables DHCP.
pub(super) async fn restore(
    stack: &mut StackInner,
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) {
    if !stack.has_stored_configuration() {
        return;
    }
    stack.take_hardware_address();
    let path = path(&stack.name);
    let stored = configuration_file::read_text(virtual_file_system, task, &path, MAXIMUM_SIZE)
        .await
        .and_then(|text| text.as_deref().map(Configuration::parse).transpose());
    let configuration = match stored {
        Ok(configuration) => configuration.unwrap_or(Configuration::Dhcp),
        Err(error) => {
            log::warning!("network: {path} is not used, DHCP is enabled: {error}");
            Configuration::Dhcp
        }
    };
    if let Err(error) = stack.apply(&configuration) {
        log::warning!("network: {path} is not applied completely: {error}");
    }
}

/// Replace the file. A power loss leaves the old or the new content.
async fn write(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    name: &str,
    text: &str,
) -> Result<()> {
    let path = path(name);
    let temporary = format!("{path}.new");
    let mut file = File::open_with_permissions(
        virtual_file_system,
        task,
        temporary.as_str(),
        Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
        Permissions::new(
            Permission::READ_WRITE,
            Permission::Read,
            Permission::Read,
            Special::NONE,
        ),
    )
    .await?;
    let written = async {
        let mut bytes = text.as_bytes();
        while !bytes.is_empty() {
            let length = file.write(bytes).await?;
            if length == 0 {
                return Err(Kind::InputOutput);
            }
            bytes = &bytes[length..];
        }
        file.flush().await
    }
    .await;
    let closed = file.close(virtual_file_system).await;
    written?;
    closed?;
    virtual_file_system
        .rename(task, &temporary.as_str(), &path.as_str())
        .await
}

/// See [`Manager::save_configuration`].
pub(super) async fn save(manager: &Manager, task: TaskIdentifier, name: &str) -> Result<()> {
    if manager.task_manager.get_user(task).map_err(Kind::from)? != UserIdentifier::ROOT {
        return Err(Kind::PermissionDenied);
    }
    let stack = {
        let stacks = manager.stacks.read().await;
        Manager::find_stack(&stacks, name)
            .await
            .ok_or(Kind::DeviceUnavailable)?
    };
    // Held from the read to the rename: a later save has the later values.
    let _guard = manager.save_lock.lock().await;
    let text = stack
        .with_mutable_no_wake(StackInner::stored_configuration)
        .await?;
    write(
        manager.virtual_file_system,
        task::Manager::ROOT_TASK_IDENTIFIER,
        name,
        &text,
    )
    .await
}

#[cfg(test)]
mod tests;
