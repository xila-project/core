use core::{mem::offset_of, net::IpAddr};

use io_error::Kind;
use smoltcp::wire::IpCidr;

use crate::IpAddressAbi;

shared::plain_data! {
    #[repr(C)]
    /// Plain-data payload of an [`IpCidr`]: 24 bytes with an alignment of 4,
    /// and every byte pattern is a valid value. Layout: `family` at offset 0 (a
    /// `u32` tag), `address` at offset 4 (16 bytes), `prefix_length` at offset
    /// 20, `reserved` at offset 21 (3 bytes, must be zero). `family` is `0` for
    /// IPv4 and `1` for IPv6; any other value, a non-zero `reserved`, a prefix
    /// length above 32 (IPv4) or 128 (IPv6), or non-zero bytes in the trailing
    /// 12 address bytes of an IPv4 address is rejected with `InvalidArgument`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct IpCidrAbi {
        pub family: u32,
        pub address: [u8; 16],
        pub prefix_length: u8,
        pub reserved: [u8; 3],
    }
}

const _: () = {
    assert!(size_of::<IpCidrAbi>() == 24);
    assert!(align_of::<IpCidrAbi>() == 4);
    assert!(offset_of!(IpCidrAbi, family) == 0);
    assert!(offset_of!(IpCidrAbi, address) == 4);
    assert!(offset_of!(IpCidrAbi, prefix_length) == 20);
    assert!(offset_of!(IpCidrAbi, reserved) == 21);
};

impl From<IpCidr> for IpCidrAbi {
    fn from(value: IpCidr) -> Self {
        let IpAddressAbi { family, address } = IpAddr::from(value.address()).into();
        Self {
            family,
            address,
            prefix_length: value.prefix_len(),
            reserved: [0; 3],
        }
    }
}

impl TryFrom<IpCidrAbi> for IpCidr {
    type Error = Kind;

    fn try_from(value: IpCidrAbi) -> io_error::Result<Self> {
        let IpCidrAbi {
            family,
            address,
            prefix_length,
            reserved,
        } = value;
        let address = IpAddr::try_from(IpAddressAbi { family, address })?;
        let maximum = if address.is_ipv4() { 32 } else { 128 };
        // smoltcp stops the program for a longer prefix.
        if reserved != [0; 3] || prefix_length > maximum {
            return Err(Kind::InvalidArgument);
        }
        Ok(IpCidr::new(address.into(), prefix_length))
    }
}

#[cfg(test)]
mod abi_tests {
    use super::*;

    fn cidr(address: impl Into<IpAddr>, prefix_length: u8) -> IpCidr {
        IpCidr::new(address.into().into(), prefix_length)
    }

    #[test]
    fn ip_cidr_abi_round_trips() {
        for (cidr, family, prefix_length) in [
            (cidr([10, 0, 0, 1], 32), 0, 32),
            (cidr([0x2001, 0xdb8, 0, 0, 0, 0, 0, 0], 128), 1, 128),
        ] {
            let abi = IpCidrAbi::from(cidr);
            assert_eq!((abi.family, abi.prefix_length), (family, prefix_length));
            assert_eq!(IpCidr::try_from(abi), Ok(cidr));
        }
    }

    #[test]
    fn ip_cidr_abi_rejects_unknown_families_and_prefixes() {
        let unknown_family = IpCidrAbi {
            family: 5,
            address: [0; 16],
            prefix_length: 24,
            reserved: [0; 3],
        };
        assert_eq!(IpCidr::try_from(unknown_family), Err(Kind::InvalidArgument));
        let ipv4_too_long = IpCidrAbi {
            family: 0,
            address: [0; 16],
            prefix_length: 33,
            reserved: [0; 3],
        };
        assert_eq!(IpCidr::try_from(ipv4_too_long), Err(Kind::InvalidArgument));
        let ipv6_too_long = IpCidrAbi {
            family: 1,
            address: [0; 16],
            prefix_length: 129,
            reserved: [0; 3],
        };
        assert_eq!(IpCidr::try_from(ipv6_too_long), Err(Kind::InvalidArgument));
    }

    #[test]
    fn ip_cidr_abi_rejects_non_zero_reserved_and_ipv4_trailing_bytes() {
        let mut reserved = IpCidrAbi::from(cidr([10, 0, 0, 1], 24));
        reserved.reserved = [1, 0, 0];
        assert_eq!(IpCidr::try_from(reserved), Err(Kind::InvalidArgument));
        let mut trailing = IpCidrAbi::from(cidr([10, 0, 0, 1], 24));
        trailing.address[15] = 1;
        assert_eq!(IpCidr::try_from(trailing), Err(Kind::InvalidArgument));
    }
}
