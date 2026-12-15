#![no_main]

use libfuzzer_sys::fuzz_target;
use network::fuzzing::parse_mqtt_command;

// Frames that an application writes to the MQTT client device. The parser
// reads guest bytes, so it must reject or accept every input without a panic.
fuzz_target!(|data: &[u8]| {
    parse_mqtt_command(data);
});
