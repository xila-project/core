#![no_main]

use libfuzzer_sys::fuzz_target;
use network::fuzzing::{
    MAXIMUM_MULTICAST_DNS_CONFIGURATION_SIZE, is_valid_multicast_dns_host_name,
    parse_multicast_dns_configuration,
};

// The multicast DNS configuration reader:
// `/configuration/system/multicast_dns.json` is read up to
// `MAXIMUM_MULTICAST_DNS_CONFIGURATION_SIZE` bytes and parsed with miniserde.
fuzz_target!(|data: &[u8]| {
    if data.len() > MAXIMUM_MULTICAST_DNS_CONFIGURATION_SIZE {
        return;
    }
    let Ok(text) = core::str::from_utf8(data) else {
        return;
    };
    if let Some((_enabled, Some(host_name))) = parse_multicast_dns_configuration(text) {
        assert!(is_valid_multicast_dns_host_name(&host_name));
    }
});
