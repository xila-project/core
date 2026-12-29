use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex,
    mutex::{Mutex, MutexGuard},
};

use io_error::{Kind, Result};

use super::{DacController, maximum_value};

/// Simulated DAC output that records its most recent raw code.
pub struct DacMock {
    resolution_bits: u8,
    value: Mutex<CriticalSectionRawMutex, Option<u16>>,
}

impl DacMock {
    /// Creates a disabled output with the requested resolution.
    pub const fn new(resolution_bits: u8) -> Self {
        assert!(
            resolution_bits > 0 && resolution_bits <= 16,
            "DAC mock resolution must be from 1 to 16 bits"
        );
        Self {
            resolution_bits,
            value: Mutex::new(None),
        }
    }

    /// Returns the last output code, or `None` when the output is disabled.
    pub fn value(&self) -> Option<u16> {
        *self.lock()
    }

    fn lock(&self) -> MutexGuard<'_, CriticalSectionRawMutex, Option<u16>> {
        self.value
            .try_lock()
            .expect("DAC mock value is already locked")
    }
}

impl DacController for DacMock {
    fn resolution_bits(&self) -> u8 {
        self.resolution_bits
    }

    fn set_value(&self, value: u16) -> Result<()> {
        if value > maximum_value(self.resolution_bits) {
            return Err(Kind::InvalidArgument);
        }
        *self.lock() = Some(value);
        Ok(())
    }

    fn disable(&self) -> Result<()> {
        *self.lock() = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use io_error::Kind;

    use super::{DacController, DacMock};

    #[test]
    fn output_value_is_recorded_and_disabled() {
        let mock = DacMock::new(8);
        assert_eq!(mock.value(), None);

        mock.set_value(127).unwrap();
        assert_eq!(mock.value(), Some(127));

        mock.disable().unwrap();
        assert_eq!(mock.value(), None);
    }

    #[test]
    fn output_code_above_full_scale_is_rejected() {
        let mock = DacMock::new(8);
        mock.set_value(200).unwrap();

        assert_eq!(mock.set_value(256), Err(Kind::InvalidArgument));
        assert_eq!(mock.value(), Some(200));
    }
}
