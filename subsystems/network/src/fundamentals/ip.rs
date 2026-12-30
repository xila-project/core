use core::{
    mem::offset_of,
    net::{IpAddr, Ipv6Addr},
};

use io_error::Kind;

shared::plain_data! {
    #[repr(C)]
    /// Plain-data payload of an [`IpAddr`]: 20 bytes with an alignment of 4,
    /// and every byte pattern is a valid value. Layout: `family` at offset 0 (a
    /// `u32` tag), `address` at offset 4 (16 bytes). `family` is `0` for IPv4
    /// and `1` for IPv6; any other value is rejected with `InvalidArgument`, as
    /// are non-zero bytes in the trailing 12 address bytes of an IPv4 address.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
    pub struct IpAddressAbi {
        pub family: u32,
        pub address: [u8; 16],
    }
}

const _: () = {
    assert!(size_of::<IpAddressAbi>() == 20);
    assert!(align_of::<IpAddressAbi>() == 4);
    assert!(offset_of!(IpAddressAbi, family) == 0);
    assert!(offset_of!(IpAddressAbi, address) == 4);
};

impl From<IpAddr> for IpAddressAbi {
    fn from(value: IpAddr) -> Self {
        match value {
            IpAddr::V4(value) => {
                let mut address = [0; 16];
                address[..4].copy_from_slice(&value.octets());
                Self { family: 0, address }
            }
            IpAddr::V6(value) => Self {
                family: 1,
                address: value.octets(),
            },
        }
    }
}

impl TryFrom<IpAddressAbi> for IpAddr {
    type Error = Kind;

    fn try_from(value: IpAddressAbi) -> io_error::Result<Self> {
        match (value.family, value.address) {
            // An IPv4 address uses only the first 4 address bytes; the
            // trailing 12 must be zero.
            (0, [a, b, c, d, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]) => Ok([a, b, c, d].into()),
            (1, address) => Ok(Ipv6Addr::from(address).into()),
            _ => Err(Kind::InvalidArgument),
        }
    }
}

#[cfg(test)]
mod abi_tests {
    use super::*;

    #[test]
    fn ip_address_abi_round_trips() {
        for (address, family, bytes) in [
            (
                IpAddr::from([192, 168, 0, 1]),
                0,
                [192, 168, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            ),
            (
                IpAddr::from([0x2001, 0xdb8, 0, 0, 0, 0, 0, 1]),
                1,
                [0x20, 1, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            ),
        ] {
            let abi = IpAddressAbi {
                family,
                address: bytes,
            };
            assert_eq!(IpAddressAbi::from(address), abi);
            assert_eq!(IpAddr::try_from(abi), Ok(address));
        }
    }

    #[test]
    fn ip_address_abi_rejects_an_unknown_family() {
        let abi = IpAddressAbi {
            family: 2,
            address: [0; 16],
        };
        assert_eq!(IpAddr::try_from(abi), Err(Kind::InvalidArgument));
    }

    #[test]
    fn ip_address_abi_rejects_non_zero_ipv4_trailing_bytes() {
        for index in 4..16 {
            let mut abi = IpAddressAbi::from(IpAddr::from([192, 168, 0, 1]));
            abi.address[index] = 1;
            assert_eq!(IpAddr::try_from(abi), Err(Kind::InvalidArgument));
        }
    }
}
