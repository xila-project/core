use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex,
    mutex::{Mutex, MutexGuard},
};

use io_error::{Kind, Result};

use super::{AdcController, Capabilities, Configuration, full_scale};

/// Simulated ADC with `N` channels. Each channel holds a settable raw value;
/// values above full scale are clamped to the resolution on read.
pub struct AdcMock<const N: usize> {
    defaults: (u8, Option<u32>),
    resolution_bits: u8,
    reference_millivolts: Option<u32>,
    samples: Mutex<CriticalSectionRawMutex, [u16; N]>,
}

impl<const N: usize> AdcMock<N> {
    pub const fn new(
        resolution_bits: u8,
        reference_millivolts: Option<u32>,
        samples: [u16; N],
    ) -> Self {
        const {
            assert!(
                N <= u8::MAX as usize,
                "ADC mock supports at most 255 channels"
            )
        };
        Self {
            defaults: (resolution_bits, reference_millivolts),
            resolution_bits,
            reference_millivolts,
            samples: Mutex::new(samples),
        }
    }

    /// Sets the simulated raw value of `channel`.
    pub fn set_sample(&self, channel: u8, value: u16) -> Result<()> {
        let index = self.index(channel)?;
        self.samples()[index] = value;
        Ok(())
    }

    fn samples(&self) -> MutexGuard<'_, CriticalSectionRawMutex, [u16; N]> {
        self.samples
            .try_lock()
            .expect("ADC mock samples are already locked")
    }

    fn index(&self, channel: u8) -> Result<usize> {
        let index = usize::from(channel);
        if index < N {
            Ok(index)
        } else {
            Err(Kind::InvalidArgument)
        }
    }
}

impl<const N: usize> AdcController for AdcMock<N> {
    fn channel_count(&self) -> u8 {
        N as u8
    }

    fn resolution_bits(&self) -> u8 {
        self.resolution_bits
    }

    fn reference_millivolts(&self) -> Option<u32> {
        self.reference_millivolts
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resolution: true,
            reference: true,
            ..Capabilities::default()
        }
    }

    fn reset_configuration(&mut self) {
        (self.resolution_bits, self.reference_millivolts) = self.defaults;
    }

    fn configure(&mut self, configuration: Configuration) -> Result<()> {
        if configuration.attenuation_tenths_decibel.is_some()
            || matches!(configuration.resolution_bits, Some(0 | 17..))
            || configuration.reference_millivolts == Some(0)
        {
            return Err(Kind::Unsupported);
        }
        if let Some(bits) = configuration.resolution_bits {
            self.resolution_bits = bits;
        }
        if let Some(reference) = configuration.reference_millivolts {
            self.reference_millivolts = Some(reference);
        }
        Ok(())
    }

    fn read_raw(&mut self, channel: u8) -> Result<u16> {
        let index = self.index(channel)?;
        Ok(self.samples()[index].min(full_scale(self.resolution_bits)))
    }
}

#[cfg(test)]
mod tests {
    use io_error::Kind;

    use super::AdcMock;
    use crate::adc::{AdcController, Configuration};

    #[test]
    fn read_returns_set_value() {
        let mut mock = AdcMock::new(12, Some(3300), [0x0123, 0x0456]);
        assert_eq!(mock.read_raw(1), Ok(0x0456));
        mock.set_sample(1, 0x0ABC).unwrap();
        assert_eq!(mock.read_raw(1), Ok(0x0ABC));
    }

    #[test]
    fn invalid_channel_is_rejected() {
        let mut mock = AdcMock::new(12, None, [0; 2]);
        assert_eq!(mock.read_raw(2), Err(Kind::InvalidArgument));
        assert_eq!(mock.set_sample(2, 1), Err(Kind::InvalidArgument));
        assert_eq!(mock.channel_count(), 2);
    }

    #[test]
    fn resolution_clamps_value() {
        let mut mock = AdcMock::new(10, None, [0xFFFF]);
        assert_eq!(mock.read_raw(0), Ok(1023));
        assert_eq!(mock.resolution_bits(), 10);
    }

    #[test]
    fn reference_is_reported_as_configured() {
        let mock: AdcMock<1> = AdcMock::new(12, None, [0]);
        assert_eq!(mock.reference_millivolts(), None);
    }

    #[test]
    fn capabilities_report_the_settable_fields() {
        let mock: AdcMock<2> = AdcMock::new(12, Some(3300), [0; 2]);
        let capabilities = mock.capabilities();
        assert!(capabilities.resolution);
        assert!(capabilities.reference);
        assert!(!capabilities.attenuation);
        assert!(!capabilities.calibrated_voltage);
    }

    #[test]
    fn configure_changes_the_settings_and_the_reads_follow() {
        let mut mock = AdcMock::new(12, Some(3300), [0xFFFF]);
        mock.configure(Configuration {
            resolution_bits: Some(10),
            reference_millivolts: Some(1_000),
            attenuation_tenths_decibel: None,
        })
        .unwrap();
        assert_eq!(mock.resolution_bits(), 10);
        assert_eq!(mock.reference_millivolts(), Some(1_000));
        // The raw read clamps to the new full scale and the millivolt read uses both.
        assert_eq!(mock.read_raw(0), Ok(1_023));
        assert_eq!(mock.read_millivolts(0), Ok(1_000));
        // An absent field keeps its current value.
        mock.configure(Configuration {
            resolution_bits: Some(8),
            ..Configuration::default()
        })
        .unwrap();
        assert_eq!(mock.resolution_bits(), 8);
        assert_eq!(mock.reference_millivolts(), Some(1_000));
        assert_eq!(mock.read_raw(0), Ok(255));
    }

    #[test]
    fn configure_rejects_unsupported_changes_and_keeps_the_settings() {
        let mut mock = AdcMock::new(12, Some(3300), [0]);
        for configuration in [
            Configuration {
                attenuation_tenths_decibel: Some(30),
                ..Configuration::default()
            },
            Configuration {
                resolution_bits: Some(0),
                ..Configuration::default()
            },
            Configuration {
                resolution_bits: Some(17),
                ..Configuration::default()
            },
            Configuration {
                reference_millivolts: Some(0),
                ..Configuration::default()
            },
        ] {
            assert_eq!(mock.configure(configuration), Err(Kind::Unsupported));
        }
        // An empty change is accepted and keeps every setting.
        assert_eq!(mock.configure(Configuration::default()), Ok(()));
        assert_eq!(mock.resolution_bits(), 12);
        assert_eq!(mock.reference_millivolts(), Some(3300));
    }

    #[test]
    fn reset_configuration_restores_the_initial_settings() {
        let mut mock = AdcMock::new(12, Some(3300), [0xFFFF]);
        mock.configure(Configuration {
            resolution_bits: Some(10),
            reference_millivolts: Some(1_000),
            attenuation_tenths_decibel: None,
        })
        .unwrap();
        assert_eq!(mock.read_raw(0), Ok(1_023));
        mock.reset_configuration();
        assert_eq!(mock.resolution_bits(), 12);
        assert_eq!(mock.reference_millivolts(), Some(3300));
        assert_eq!(mock.read_raw(0), Ok(4_095));
        assert_eq!(mock.read_millivolts(0), Ok(3_300));
    }
}
