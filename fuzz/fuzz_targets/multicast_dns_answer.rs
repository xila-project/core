#![no_main]

use libfuzzer_sys::fuzz_target;
use network::fuzzing::read_multicast_dns_answer;

// Untrusted answers to a lookup of `homeassistant.local`. The first byte
// selects the record types of the query.
fuzz_target!(|data: &[u8]| {
    let Some((&control, packet)) = data.split_first() else {
        return;
    };
    if packet.len() > 1500 {
        return;
    }
    read_multicast_dns_answer(packet, control);
});
