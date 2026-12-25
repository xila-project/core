//! The stored configuration of one interface (decision record 0421).
//!
//! `SAVE_CONFIGURATION` takes the present configuration. The interface runner
//! writes it to `/configuration/system/network-<name>.json`, which only root
//! can write. The mount of the interface applies the file.

use alloc::{
    boxed::Box,
    format,
    string::{String, ToString},
};
use core::{
    net::Ipv4Addr,
    task::{Context, Poll},
};
use embassy_sync::waitqueue::WakerRegistration;
use file_system::{
    AccessFlags, ControlCommand, CreateFlags, DirectCharacterDevice, Flags, Permission,
    Permissions, Special,
};
use io_error::{Kind, Result};
use miniserde::{Deserialize, Serialize, json};
use shared::AnyByLayout;
use smoltcp::wire;
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

use super::stack::{Stack, StackInner};
use crate::{GET_KIND, InterfaceKind, IpAddress, IpCidr, Route, configuration_file};

/// The largest file is shorter than 160 bytes.
const MAXIMUM_SIZE: usize = 256;

/// The content of the file. A static configuration is one IPv4 address, at
/// most one default gateway and at most one name server.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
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
                ..Document::default()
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
    /// The stack stops the program for an address that is not unicast.
    fn parse(text: &str) -> Result<Self> {
        let unicast = |text: &str| {
            text.parse::<Ipv4Addr>()
                .ok()
                .filter(|address| {
                    !(address.is_unspecified() || address.is_broadcast() || address.is_multicast())
                })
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

/// The request of `SAVE_CONFIGURATION` and its result.
pub(super) struct SaveState {
    /// The text that the runner has not yet taken. A later request replaces it.
    requested: Option<String>,
    writing: bool,
    error: Option<Kind>,
    waiter: WakerRegistration,
}

impl SaveState {
    pub(super) const fn new() -> Self {
        Self {
            requested: None,
            writing: false,
            error: None,
            waiter: WakerRegistration::new(),
        }
    }

    fn take(&mut self) -> Option<String> {
        let text = self.requested.take();
        self.writing = text.is_some();
        text
    }

    fn finish(&mut self, result: Result<()>) {
        self.writing = false;
        self.error = result.err();
        self.waiter.wake();
    }

    /// The result of the last write. Ready with success if there was none.
    pub(super) fn poll_result(&mut self, context: &mut Context<'_>) -> Poll<Result<()>> {
        if self.writing || self.requested.is_some() {
            self.waiter.register(context.waker());
            return Poll::Pending;
        }
        Poll::Ready(self.error.map_or(Ok(()), Err))
    }
}

impl StackInner {
    /// Only an Ethernet or a Wi-Fi interface has a stored configuration.
    fn has_stored_configuration(&mut self) -> bool {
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

    /// Take the present configuration, for the runner to write it.
    pub(super) fn request_save(&mut self) -> Result<()> {
        if !self.has_stored_configuration() {
            return Err(Kind::Unsupported);
        }
        let text = self.present_configuration()?.serialize();
        self.persistence.requested = Some(text);
        Ok(())
    }

    /// Remove an address, and with it the gateways that only its network
    /// reaches. With the last IPv4 address, the IPv4 name servers go too.
    pub(super) fn remove_configured_address(&mut self, index: usize) {
        let Some(removed) = self.remove_ip_address(index) else {
            return;
        };
        let removed = removed.into_smoltcp();
        for index in (0..self.get_route_count()).rev() {
            let mut gateway = None;
            self.interface.routes_mut().update(|routes| {
                gateway = routes.get(index).map(|route| route.via_router);
            });
            if gateway.is_some_and(|gateway| {
                removed.contains_addr(&gateway)
                    && !self
                        .interface
                        .ip_addrs()
                        .iter()
                        .any(|address| address.contains_addr(&gateway))
            }) {
                self.remove_route(index);
            }
        }
        let is_ipv4 = |address: &wire::IpCidr| matches!(address, wire::IpCidr::Ipv4(_));
        if is_ipv4(&removed) && !self.interface.ip_addrs().iter().any(is_ipv4) {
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
            Configuration::Dhcp => self.set_dhcp_state(true),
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

/// Write the requested configuration, if there is one. The runner calls this.
pub(super) async fn save_if_requested(
    stack: &Stack,
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) {
    let request = stack
        .with_mutable_no_wake(|stack| {
            let text = stack.persistence.take()?;
            Some((stack.name.clone(), text))
        })
        .await;
    let Some((name, text)) = request else {
        return;
    };
    // On the heap: the runner is large enough without the file system.
    let result = Box::pin(write(virtual_file_system, task, &name, &text)).await;
    if let Err(error) = &result {
        log::warning!("network: the configuration of {name} is not saved: {error}");
    }
    stack
        .with_mutable_no_wake(|stack| stack.persistence.finish(result))
        .await;
}

#[cfg(test)]
mod tests;
