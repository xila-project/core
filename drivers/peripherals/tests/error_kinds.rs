#![cfg(all(
    feature = "adc",
    feature = "dac",
    feature = "human-interface",
    feature = "i2s",
    feature = "led-strip",
    feature = "one_wire",
    feature = "power",
    feature = "real-time-clock",
    feature = "sensor",
))]

//! The kind that a program sees for each error of a driver.

use drivers_peripherals::{
    PeripheralHandle, adc::AdcHandle, dac::DacHandle, human_interface::HumanInterfaceHandle,
    i2s::I2sHandle, led_strip::LedStripHandle, one_wire::OneWireHandle, power::PowerHandle,
    real_time_clock::RealTimeClockHandle, sensor::SensorHandle,
};
use file_system::ControlCommand;
use io_error::{Kind, Result};
use peripherals::{
    adc, dac, human_interface, i2s, led_strip, one_wire, power, real_time_clock, sensor,
};
use shared::AnyByLayout;

/// A driver whose operations all fail with one error.
struct Failing(Kind);

impl adc::AdcController for Failing {
    fn channel_count(&self) -> u8 {
        1
    }
    fn resolution_bits(&self) -> u8 {
        12
    }
    fn reference_millivolts(&self) -> Option<u32> {
        None
    }
    fn read_raw(&mut self, _: u8) -> Result<u16> {
        Err(self.0)
    }
}

impl dac::DacController for Failing {
    fn resolution_bits(&self) -> u8 {
        8
    }
    fn set_value(&self, _: u16) -> Result<()> {
        Err(self.0)
    }
    fn disable(&self) -> Result<()> {
        Err(self.0)
    }
}

impl human_interface::HumanInterfaceController for Failing {
    fn send_report(&mut self, _: u8, _: &[u8]) -> Result<()> {
        Err(self.0)
    }
    fn is_connected(&self) -> bool {
        true
    }
    fn indicators(&self) -> u8 {
        0
    }
}

impl i2s::I2sController for Failing {
    fn capabilities(&self) -> i2s::Capabilities {
        unreachable!()
    }
    fn configuration(&self) -> i2s::Configuration {
        i2s::Configuration::default()
    }
    fn configure(&mut self, _: i2s::Configuration) -> Result<()> {
        Err(self.0)
    }
    fn start(&mut self) -> Result<()> {
        Err(self.0)
    }
    fn stop(&mut self) -> Result<()> {
        Err(self.0)
    }
    fn status(&self) -> i2s::Status {
        unreachable!()
    }
    fn writable(&self) -> usize {
        0
    }
    fn readable(&self) -> usize {
        0
    }
    fn set_readiness_callback(&mut self, _: fn()) {}
    fn write_with(&mut self, _: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<usize> {
        Err(self.0)
    }
    fn read_with(&mut self, _: &mut dyn FnMut(&[u8]) -> usize) -> Result<usize> {
        Err(self.0)
    }
}

impl led_strip::LedStrip for Failing {
    fn configuration(&self) -> led_strip::Configuration {
        led_strip::Configuration {
            led_count: 1,
            color_order: led_strip::ColorOrder::Grb,
            chip_type: led_strip::ChipType::Ws2812,
        }
    }
    fn frame(&mut self) -> Result<&mut [u8]> {
        Err(self.0)
    }
    fn start(&mut self) -> Result<()> {
        Err(self.0)
    }
}

impl one_wire::Bus for Failing {
    fn reset(&mut self) -> Result<bool> {
        Err(self.0)
    }
    fn read_bit(&mut self) -> Result<bool> {
        Err(self.0)
    }
    fn write_bit(&mut self, _: bool) -> Result<()> {
        Err(self.0)
    }
}

impl power::PowerController for Failing {
    fn capabilities(&self) -> u8 {
        0
    }
    fn sleep(&mut self) -> Result<()> {
        Err(self.0)
    }
}

impl real_time_clock::RealTimeClockController for Failing {
    fn read(&self) -> Result<Option<real_time_clock::Time>> {
        Err(self.0)
    }
    fn write(&self, _: real_time_clock::Time) -> Result<()> {
        Err(self.0)
    }
}

impl sensor::Sensor for Failing {
    fn limits(&self, _: sensor::Quantity) -> Option<sensor::SamplingLimits> {
        Some(sensor::SamplingLimits {
            minimum_rate_millihertz: 0,
            maximum_rate_millihertz: 0,
        })
    }
    fn sample_ready(&self, _: sensor::Quantity) -> bool {
        true
    }
    fn set_readiness_callback(&mut self, _: fn()) {}
    fn sample(&mut self, _: sensor::Quantity) -> Result<sensor::Sample> {
        Err(self.0)
    }
}

fn control<C: ControlCommand>(handle: &mut impl PeripheralHandle, input: &C::Input) -> Result<()>
where
    C::Output: Default,
{
    handle.control(
        C::IDENTIFIER,
        AnyByLayout::from(input),
        AnyByLayout::from_mutable(&mut C::Output::default()),
    )
}

#[test]
fn a_node_returns_the_kind_of_the_driver_error() {
    /// Runs `operation` on a handle whose driver fails with each kind in turn.
    macro_rules! check {
        ($(|$driver:ident: $class:ident| $operation:expr => $($busy:ident)?;)*) => {$(
            $(assert_eq!($class::BUSY, Kind::$busy, stringify!($class));)?
            for kind in [
                $(Kind::$busy,)?
                Kind::InvalidArgument,
                Kind::Unsupported,
                Kind::DeviceUnavailable,
                Kind::InputOutput,
            ] {
                let $driver = Failing(kind);
                assert_eq!($operation, Err(kind), stringify!($class));
            }
        )*};
    }
    check! {
        |driver: adc| AdcHandle::new(driver).read(&mut [0; 2]) => WouldBlock;
        |driver: dac| DacHandle::new(driver).write(&[0; 2]) => ;
        |driver: human_interface| {
            let message = device::human_interface::Message::Consumer { usage: 1 };
            HumanInterfaceHandle::new(driver).write(&message.encode())
        } => WouldBlock;
        |driver: i2s| I2sHandle::new(driver).write(&[0; 16]) => ResourceBusy;
        |driver: led_strip| LedStripHandle::new(driver).unwrap().write(&[0; 3]) => WouldBlock;
        |driver: one_wire| {
            use device::one_wire::{ABI_VERSION, RESET, VersionAbi};
            control::<RESET>(&mut OneWireHandle::new(driver), &VersionAbi::new(ABI_VERSION))
        } => ;
        |driver: power| control::<device::power::SLEEP>(&mut PowerHandle::new(driver), &()) => ;
        |driver: real_time_clock| {
            use device::real_time_clock::{ABI_VERSION, GET_TIME, RealTimeClockTimeAbi};
            let request = RealTimeClockTimeAbi {
                version: ABI_VERSION,
                ..RealTimeClockTimeAbi::default()
            };
            control::<GET_TIME>(&mut RealTimeClockHandle::new(&driver), &request)
        } => ResourceBusy;
        |driver: sensor| {
            use device::sensor::{ABI_VERSION, QuantityAbi, READING_SIZE, SELECT_QUANTITY, TEMPERATURE};
            let mut handle = SensorHandle::new(driver);
            let request = QuantityAbi {
                version: ABI_VERSION,
                quantity: TEMPERATURE,
                reserved: 0,
            };
            control::<SELECT_QUANTITY>(&mut handle, &request).unwrap();
            handle.read(&mut [0; READING_SIZE])
        } => WouldBlock;
    }
}
