#![no_main]

use libfuzzer_sys::fuzz_target;
use network::fuzzing::read_multicast_dns_message;

// Untrusted multicast DNS packets parsed by the responder and answered into a
// fixed 512-byte buffer. The first byte selects probing mode.
fuzz_target!(|data: &[u8]| {
    let Some((&control, packet)) = data.split_first() else {
        return;
    };
    if packet.len() > 1500 {
        return;
    }
    read_multicast_dns_message(packet, control & 1 != 0);
});
