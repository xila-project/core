//! Xila-owned contract for one digital-to-analog output channel.
//!
//! A controller sets one raw output code or disables the channel. This
//! contract does not cover waveform generation or audio playback.

#[cfg(feature = "mock")]
mod mock;

#[cfg(feature = "mock")]
pub use mock::DacMock;

use io_error::Result;

/// Returns the largest code for a resolution, saturating at 16 bits.
pub const fn maximum_value(resolution_bits: u8) -> u16 {
    if resolution_bits >= 16 {
        u16::MAX
    } else if resolution_bits == 0 {
        0
    } else {
        ((1u32 << resolution_bits) - 1) as u16
    }
}

/// Hardware-facing contract for one DAC output channel.
pub trait DacController: Sync {
    /// Resolution of the raw output code, from 1 to 16 bits.
    fn resolution_bits(&self) -> u8;

    /// Sets the raw output code. Values above full scale return
    /// `InvalidArgument` and leave the output unchanged.
    ///
    /// Calling this after [`disable`](Self::disable) re-enables the channel.
    fn set_value(&self, value: u16) -> Result<()>;

    /// Disables the output channel. The pad stops driving a voltage and returns
    /// to high impedance (on the ESP32, the DAC channel is powered down and the
    /// pad keeps its analog configuration without an output driver). The channel
    /// can be re-enabled by the next [`set_value`](Self::set_value).
    fn disable(&self) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::maximum_value;

    #[test]
    fn maximum_value_matches_the_resolution() {
        assert_eq!(maximum_value(8), 255);
        assert_eq!(maximum_value(12), 4095);
        assert_eq!(maximum_value(16), u16::MAX);
        assert_eq!(maximum_value(0), 0);
    }
}
