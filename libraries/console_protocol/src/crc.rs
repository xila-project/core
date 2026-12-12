//! CRC-32 (IEEE 802.3, reflected polynomial `0xEDB88320`).
//!
//! The bit-by-bit form has no table, so it adds no static data. A frame holds
//! at most a few hundred bytes, so the slower computation does not limit the
//! transfer rate of a serial console.

/// CRC-32 of `data`, as in Ethernet, ZIP and PNG.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
