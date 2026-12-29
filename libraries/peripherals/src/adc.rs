//! Analog-to-digital converter contract.
//!
//! This contract is Xila-owned because embedded-hal 1.0 has no ADC trait. It
//! supports one conversion per call. A buffered controller can return queued
//! samples and signal when a read can make progress.

#[cfg(feature = "mock")]
mod mock;

#[cfg(feature = "mock")]
pub use mock::AdcMock;

use io_error::{Kind, Result};

/// The converter cannot start a conversion now. The caller can try again.
pub const BUSY: Kind = Kind::WouldBlock;

/// Largest raw code for `resolution_bits`, saturating at 16 bits.
const fn full_scale(resolution_bits: u8) -> u16 {
    if resolution_bits >= 16 {
        u16::MAX
    } else {
        ((1u32 << resolution_bits) - 1) as u16
    }
}

/// Converts a raw sample to millivolts, where the full-scale code
/// `(1 << resolution_bits) - 1` maps to `reference_millivolts`. Codes above
/// full scale are clamped. Returns 0 when `resolution_bits` is 0.
pub const fn raw_to_millivolts(raw: u16, resolution_bits: u8, reference_millivolts: u32) -> u32 {
    let full_scale = full_scale(resolution_bits) as u64;
    if full_scale == 0 {
        return 0;
    }
    let code = if raw as u64 > full_scale {
        full_scale
    } else {
        raw as u64
    };
    (code * reference_millivolts as u64 / full_scale) as u32
}

/// Optional changes. An absent value keeps the current setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Configuration {
    pub resolution_bits: Option<u8>,
    pub reference_millivolts: Option<u32>,
    pub attenuation_tenths_decibel: Option<u8>,
}

/// Settings that the controller can change at run time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub resolution: bool,
    pub reference: bool,
    pub attenuation: bool,
    /// The controller converts raw codes to millivolts with its own
    /// calibration. A controller that sets this flag must override
    /// [`AdcController::read_millivolts`]. Otherwise the node reports the
    /// `MILLIVOLTS` capability while the reading fails with `Unsupported`.
    pub calibrated_voltage: bool,
}

/// An owned converter. The node has exclusive use of its channels.
/// A controller that shares hardware must arbitrate reservations below this interface.
pub trait AdcController {
    /// Number of channels, indexed `0..channel_count()`.
    fn channel_count(&self) -> u8;

    /// Resolution of a raw sample, at most 16 bits. Samples are right-aligned.
    fn resolution_bits(&self) -> u8;

    /// Fixed reference voltage in millivolts, or `None` when the converter has none.
    fn reference_millivolts(&self) -> Option<u32>;

    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }

    /// Apply all requested changes or leave the converter unchanged.
    fn configure(&mut self, _configuration: Configuration) -> Result<()> {
        Err(Kind::Unsupported)
    }

    /// Restore the initial resolution, reference and attenuation on close.
    /// Controllers that implement `configure` must override this method.
    fn reset_configuration(&mut self) {}

    /// Claim one channel until release. An exclusively owned converter already
    /// holds all of its inputs. Shared controllers must reject a conflicting claim.
    fn reserve(&mut self, channel: u8) -> Result<()> {
        if channel >= self.channel_count() {
            return Err(Kind::InvalidArgument);
        }
        Ok(())
    }

    fn release(&mut self, _channel: u8) {}

    /// Return false only if a later transition to ready invokes the callback.
    fn sample_ready(&self, _channel: u8) -> bool {
        true
    }

    /// Invoke the callback from task context only. An interrupt handler must
    /// defer notification because the readiness hub can free waiter storage.
    fn set_readiness_callback(&mut self, _notify: fn()) {}

    /// Return one raw conversion, [`BUSY`] when the queue is empty, or
    /// [`Kind::InvalidArgument`] for a channel that the converter does not have.
    fn read_raw(&mut self, channel: u8) -> Result<u16>;

    /// Measures the voltage at the input pin in millivolts. The result is zero
    /// or more: a controller clamps a negative corrected value to zero.
    /// A controller with calibration overrides this method. The default method
    /// needs a fixed reference. It returns [`Kind::Unsupported`] before it
    /// starts a conversion when the controller has neither calibration nor a
    /// fixed reference. Otherwise it performs one raw conversion.
    fn read_millivolts(&mut self, channel: u8) -> Result<u32> {
        let reference = self.reference_millivolts().ok_or(Kind::Unsupported)?;
        let raw = self.read_raw(channel)?;
        Ok(raw_to_millivolts(raw, self.resolution_bits(), reference))
    }
}

#[cfg(test)]
mod tests {
    use io_error::{Kind, Result};

    use super::{AdcController, Capabilities, Configuration, raw_to_millivolts};

    struct Fixed {
        reference: Option<u32>,
        raw: u16,
        conversions: u8,
    }

    impl AdcController for Fixed {
        fn channel_count(&self) -> u8 {
            1
        }

        fn resolution_bits(&self) -> u8 {
            12
        }

        fn reference_millivolts(&self) -> Option<u32> {
            self.reference
        }

        fn read_raw(&mut self, _: u8) -> Result<u16> {
            self.conversions += 1;
            Ok(self.raw)
        }
    }

    #[test]
    fn default_method_handles_the_largest_reference() {
        let mut adc = Fixed {
            reference: Some(u32::MAX),
            raw: 4095,
            conversions: 0,
        };
        assert_eq!(adc.read_millivolts(0), Ok(u32::MAX));
        adc.raw = 0xFFFF;
        assert_eq!(adc.read_millivolts(0), Ok(u32::MAX));
        adc.raw = 0;
        assert_eq!(adc.read_millivolts(0), Ok(0));
    }

    #[test]
    fn default_method_without_reference_does_not_convert() {
        let mut adc = Fixed {
            reference: None,
            raw: 100,
            conversions: 0,
        };
        assert_eq!(adc.read_millivolts(0), Err(Kind::Unsupported));
        assert_eq!(adc.conversions, 0);
    }

    #[test]
    fn full_scale_maps_to_reference() {
        assert_eq!(raw_to_millivolts(4095, 12, 3300), 3300);
        assert_eq!(raw_to_millivolts(0, 12, 3300), 0);
        assert_eq!(raw_to_millivolts(2048, 12, 3300), 1650);
    }

    #[test]
    fn codes_above_full_scale_are_clamped() {
        assert_eq!(raw_to_millivolts(0xFFFF, 12, 3300), 3300);
        assert_eq!(raw_to_millivolts(0xFFFF, 16, 1000), 1000);
    }

    #[test]
    fn zero_resolution_yields_zero() {
        assert_eq!(raw_to_millivolts(1, 0, 3300), 0);
    }

    #[test]
    fn default_optional_operations_keep_their_contract() {
        let mut adc = Fixed {
            reference: Some(3300),
            raw: 100,
            conversions: 0,
        };
        // A controller that overrides nothing reports no optional settings.
        assert_eq!(adc.capabilities(), Capabilities::default());
        assert_eq!(
            adc.configure(Configuration {
                resolution_bits: Some(10),
                reference_millivolts: None,
                attenuation_tenths_decibel: None,
            }),
            Err(Kind::Unsupported)
        );
        // The no-op session hooks and the readiness callback stay callable.
        adc.reset_configuration();
        adc.release(0);
        assert!(adc.sample_ready(0));
        adc.set_readiness_callback(notify);
        // Reservations are bounded by the channel count.
        assert_eq!(adc.reserve(0), Ok(()));
        assert_eq!(adc.reserve(1), Err(Kind::InvalidArgument));
    }

    fn notify() {}
}
