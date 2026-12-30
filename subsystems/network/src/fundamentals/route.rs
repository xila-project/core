use core::{
    mem::offset_of,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    time::Duration,
};

use io_error::Kind;
use smoltcp::{
    time::Instant,
    wire::{IpCidr, Ipv4Cidr, Ipv6Cidr},
};

use crate::{IpAddressAbi, IpCidrAbi};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub cidr: IpCidr,
    pub via_router: IpAddr,
    /// Absolute monotonic time in the time manager source's epoch, not UTC.
    pub preferred_until: Option<Duration>,
    /// Absolute monotonic time in the time manager source's epoch, not UTC.
    pub expires_at: Option<Duration>,
}

shared::plain_data! {
    #[repr(C)]
    /// Plain-data payload of an optional [`Duration`]: 16 bytes with an
    /// alignment of 8, and every byte pattern is a valid value. Layout:
    /// `seconds` at offset 0, `nanoseconds` at offset 8, `present` at offset
    /// 12, `reserved` at offset 13 (3 bytes, must be zero). `present` is `0` or
    /// `1`; any other value is rejected with `InvalidArgument`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct OptionalDurationAbi {
        pub seconds: u64,
        pub nanoseconds: u32,
        pub present: u8,
        pub reserved: [u8; 3],
    }
}

const _: () = {
    assert!(size_of::<OptionalDurationAbi>() == 16);
    assert!(align_of::<OptionalDurationAbi>() == 8);
    assert!(offset_of!(OptionalDurationAbi, seconds) == 0);
    assert!(offset_of!(OptionalDurationAbi, nanoseconds) == 8);
    assert!(offset_of!(OptionalDurationAbi, present) == 12);
    assert!(offset_of!(OptionalDurationAbi, reserved) == 13);
};

impl From<Option<Duration>> for OptionalDurationAbi {
    fn from(value: Option<Duration>) -> Self {
        match value {
            Some(duration) => Self {
                seconds: duration.as_secs(),
                nanoseconds: duration.subsec_nanos(),
                present: 1,
                reserved: [0; 3],
            },
            None => Self::default(),
        }
    }
}

impl TryFrom<OptionalDurationAbi> for Option<Duration> {
    type Error = Kind;

    fn try_from(value: OptionalDurationAbi) -> io_error::Result<Self> {
        match value.present {
            0 if value.seconds == 0 && value.nanoseconds == 0 && value.reserved == [0; 3] => {
                Ok(None)
            }
            1 => {
                if value.nanoseconds >= 1_000_000_000 || value.reserved != [0; 3] {
                    return Err(Kind::InvalidArgument);
                }
                Ok(Some(Duration::new(value.seconds, value.nanoseconds)))
            }
            _ => Err(Kind::InvalidArgument),
        }
    }
}

shared::plain_data! {
    #[repr(C)]
    /// Plain-data payload of a [`Route`]: 80 bytes with an alignment of 8, and
    /// every byte pattern is a valid value. Layout: `cidr` at offset 0,
    /// `via_router` at offset 24, `reserved` at offset 44 (4 bytes, must be
    /// zero), `preferred_until` at offset 48, `expires_at` at offset 64.
    /// Unknown families and invalid optional durations are rejected with
    /// `InvalidArgument` when converting back.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct RouteAbi {
        pub cidr: IpCidrAbi,
        pub via_router: IpAddressAbi,
        pub reserved: [u8; 4],
        pub preferred_until: OptionalDurationAbi,
        pub expires_at: OptionalDurationAbi,
    }
}

const _: () = {
    assert!(size_of::<RouteAbi>() == 80);
    assert!(align_of::<RouteAbi>() == 8);
    assert!(offset_of!(RouteAbi, cidr) == 0);
    assert!(offset_of!(RouteAbi, via_router) == 24);
    assert!(offset_of!(RouteAbi, reserved) == 44);
    assert!(offset_of!(RouteAbi, preferred_until) == 48);
    assert!(offset_of!(RouteAbi, expires_at) == 64);
};

impl From<Route> for RouteAbi {
    fn from(value: Route) -> Self {
        Self {
            cidr: value.cidr.into(),
            via_router: value.via_router.into(),
            reserved: [0; 4],
            preferred_until: value.preferred_until.into(),
            expires_at: value.expires_at.into(),
        }
    }
}

impl TryFrom<RouteAbi> for Route {
    type Error = Kind;

    fn try_from(value: RouteAbi) -> io_error::Result<Self> {
        if value.reserved != [0; 4] {
            return Err(Kind::InvalidArgument);
        }
        Ok(Self {
            cidr: value.cidr.try_into()?,
            via_router: value.via_router.try_into()?,
            preferred_until: value.preferred_until.try_into()?,
            expires_at: value.expires_at.try_into()?,
        })
    }
}

impl Route {
    pub const fn new_default_ipv4(via_router: [u8; 4]) -> Self {
        Self {
            cidr: IpCidr::Ipv4(Ipv4Cidr::new(Ipv4Addr::UNSPECIFIED, 0)),
            via_router: IpAddr::V4(Ipv4Addr::from_octets(via_router)),
            preferred_until: None,
            expires_at: None,
        }
    }

    pub const fn new_default_ipv6(via_router: [u16; 8]) -> Self {
        Self {
            cidr: IpCidr::Ipv6(Ipv6Cidr::new(Ipv6Addr::UNSPECIFIED, 0)),
            via_router: IpAddr::V6(Ipv6Addr::from_segments(via_router)),
            preferred_until: None,
            expires_at: None,
        }
    }

    pub(crate) fn from_smoltcp(route: smoltcp::iface::Route) -> Self {
        let duration = |time: Instant| Duration::from_micros(time.total_micros() as u64);

        Self {
            cidr: route.cidr,
            via_router: route.via_router.into(),
            preferred_until: route.preferred_until.map(duration),
            expires_at: route.expires_at.map(duration),
        }
    }

    pub(crate) fn into_smoltcp(self) -> smoltcp::iface::Route {
        let instant = |time: Duration| Instant::from_micros(time.as_micros() as i64);

        smoltcp::iface::Route {
            cidr: self.cidr,
            via_router: self.via_router.into(),
            preferred_until: self.preferred_until.map(instant),
            expires_at: self.expires_at.map(instant),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Route;
    use core::time::Duration;

    #[test]
    fn smoltcp_conversion_keeps_whole_seconds() {
        for route in [
            Route::new_default_ipv4([192, 0, 2, 1]),
            Route::new_default_ipv6([0xfe80, 0, 0, 0, 0, 0, 0, 1]),
        ] {
            let route = Route {
                preferred_until: Some(Duration::from_millis(30_500)),
                expires_at: Some(Duration::from_secs(60)),
                ..route
            };
            let converted = route.into_smoltcp();
            assert_eq!(converted.cidr.prefix_len(), 0);
            assert!(converted.cidr.contains_addr(&converted.via_router));
            assert!(Route::from_smoltcp(converted) == route);
        }
    }
}

#[cfg(test)]
mod abi_tests {
    use super::*;

    #[test]
    fn route_abi_round_trips() {
        let route = Route {
            cidr: IpCidr::Ipv4(Ipv4Cidr::new(Ipv4Addr::new(192, 168, 0, 0), 24)),
            via_router: [192, 168, 0, 1].into(),
            preferred_until: Some(Duration::from_millis(1500)),
            expires_at: None,
        };
        assert!(Route::try_from(RouteAbi::from(route)).unwrap() == route);
    }

    #[test]
    fn optional_duration_abi_rejects_unknown_values() {
        assert_eq!(
            Option::<Duration>::try_from(OptionalDurationAbi {
                seconds: 1,
                nanoseconds: 0,
                present: 2,
                reserved: [0; 3],
            }),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(
            Option::<Duration>::try_from(OptionalDurationAbi {
                seconds: 1,
                nanoseconds: 1_000_000_000,
                present: 1,
                reserved: [0; 3],
            }),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(
            Option::<Duration>::try_from(OptionalDurationAbi {
                seconds: 3,
                nanoseconds: 4,
                present: 0,
                reserved: [0; 3],
            }),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(
            Option::<Duration>::try_from(OptionalDurationAbi {
                seconds: 3,
                nanoseconds: 4,
                present: 1,
                reserved: [0; 3],
            })
            .unwrap(),
            Some(Duration::new(3, 4))
        );
    }

    #[test]
    fn route_abi_rejects_an_invalid_nested_value() {
        let mut route = RouteAbi::default();
        route.cidr.family = 8;
        assert_eq!(Route::try_from(route).err(), Some(Kind::InvalidArgument));
        let route = RouteAbi {
            reserved: [1, 0, 0, 0],
            ..RouteAbi::default()
        };
        assert_eq!(Route::try_from(route).err(), Some(Kind::InvalidArgument));
    }
}
