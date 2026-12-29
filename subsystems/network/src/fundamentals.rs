mod cidr;
mod dns;
mod ip;
mod kind;
mod route;

pub use cidr::IpCidrAbi;
pub use dns::DnsQueryKind;
pub use ip::IpAddressAbi;
pub use kind::InterfaceKind;
pub use route::{OptionalDurationAbi, Route, RouteAbi};

pub type MacAddress = [u8; 6];
