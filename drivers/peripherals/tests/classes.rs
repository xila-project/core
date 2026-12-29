#![cfg(all(
    target_os = "linux",
    feature = "vfs",
    feature = "adc",
    feature = "can",
    feature = "dac",
    feature = "gpio",
    feature = "human-interface",
    feature = "i2c",
    feature = "i2s",
    feature = "led-strip",
    feature = "one_wire",
    feature = "pwm",
    feature = "real-time-clock",
    feature = "sensor",
    feature = "spi",
    feature = "uart",
    feature = "usb-device",
))]

//! What the nodes of all peripheral classes have in common: their directory, their name,
//! their owner, their group and their mode.

extern crate alloc;

mod support;

use drivers_peripherals::{
    DeviceClass, adc::AdcHandle, can::CanHandle, dac::DacHandle, gpio::GpioHandle,
    human_interface::HumanInterfaceHandle, i2c::I2cHandle, i2s::I2sHandle,
    led_strip::LedStripHandle, one_wire::OneWireHandle, pwm::PwmHandle,
    real_time_clock::mount_real_time_clock, sensor::SensorHandle, spi::mount_spi_device,
    uart::mount_uart, usb_device::UsbDeviceHandle,
};
use io_error::Kind;
use peripherals::{
    adc::AdcMock,
    can::{BusConfiguration, MockCanBus, Mode},
    dac::DacMock,
    gpio::{GpioMock, LineCapabilities, LineId},
    human_interface::HumanInterfaceMock,
    i2c::{self, MockI2cController},
    i2s::{I2sMock, I2sMockLine},
    led_strip::{self, ChipType, ColorOrder, LedStripMock, LedStripMockState},
    one_wire::MockBus,
    pwm::{ChannelId, PwmMock},
    real_time_clock::MockRealTimeClock,
    sensor::{Quantity, SensorMock},
    spi::{self, SpiMock},
    uart::{self, LoopbackUart},
    usb_device::BusState,
};
use portable_atomic::AtomicBool;
use support::initialize;
use users::{GroupIdentifier, UserIdentifier, names::SUDO_GROUP_IDENTIFIER};

const DEFAULT_MODE: u16 = 0o766;

static CAN: MockCanBus = MockCanBus::new();
static CLOCK: MockRealTimeClock = MockRealTimeClock::new(None);
static CONNECTED: AtomicBool = AtomicBool::new(true);
static GPIO: GpioMock<1> = GpioMock::new([LineCapabilities {
    input: true,
    output: true,
    pull_up: true,
    pull_down: true,
    open_drain: true,
}]);
static LINE: I2sMockLine<16> = I2sMockLine::new();
static PWM: PwmMock<1> = PwmMock::new(1, 1_000, 100);
static STRIP: LedStripMockState<3> = LedStripMockState::new();
static UART: LoopbackUart<4> = LoopbackUart::new(uart::Capabilities {
    min_baud_rate: 9_600,
    max_baud_rate: 921_600,
    data_five: true,
    data_six: true,
    data_seven: true,
    data_eight: true,
    stop_two: true,
    parity_even: true,
    parity_odd: true,
    rts_cts: true,
    xon_xoff: false,
});
static USB: BusState = BusState::new();

/// Checks the owner, the group and the mode of a node.
async fn check_access(
    system: &virtual_file_system::VirtualFileSystem,
    path: &str,
    group: GroupIdentifier,
    mode: u16,
) {
    let node = system.get_statistics(&path).await.unwrap();
    assert_eq!(
        (node.user, node.group, node.permissions.as_u16()),
        (UserIdentifier::ROOT, group, mode),
        "{path}"
    );
}

#[task::test]
async fn each_class_has_its_directory_and_access_and_refuses_a_wrong_name() {
    let (task, system) = initialize().await;

    /// Mounts a node of each class with a wrong name and then with a valid name.
    macro_rules! check {
        ($($directory:literal, $group:expr, $mode:expr => |$name:ident| $mount:expr;)*) => {$(
            for $name in ["", ".", "..", "a/b", "/node"] {
                assert_eq!($mount.await, Err(Kind::InvalidPath), "{} {:?}", $directory, $name);
            }
            let $name = "node.0";
            $mount.await.unwrap();
            let path = concat!("/devices/", $directory, "/node.0");
            check_access(system, path, $group, $mode).await;
        )*};
    }
    const ROOT: GroupIdentifier = GroupIdentifier::ROOT;
    check! {
        "adc", ROOT, DEFAULT_MODE => |name| AdcHandle::new(AdcMock::<1>::new(12, None, [0])).mount(system, task, name);
        "can", ROOT, DEFAULT_MODE => |name| CanHandle::new(CAN.controller(0).unwrap(), BusConfiguration {
                nominal_bit_rate: 500_000,
                data_bit_rate: None,
                mode: Mode::Normal,
            }).unwrap().mount(system, task, name);
        "dac", ROOT, DEFAULT_MODE => |name| DacHandle::new(DacMock::new(8)).mount(system, task, name);
        "gpio", ROOT, DEFAULT_MODE => |name| GpioHandle::new(&GPIO, LineId::new(0)).mount(system, task, name);
        "human_interface", SUDO_GROUP_IDENTIFIER, 0o660 => |name| {
            HumanInterfaceHandle::new(HumanInterfaceMock::new()).mount(system, task, name)
        };
        "i2c", ROOT, DEFAULT_MODE => |name| I2cHandle::new(MockI2cController::<1>::new(i2c::Capabilities {
                ten_bit: false,
                max_frequency_hz: 400_000,
            }), i2c::BusConfig::new(100_000)).unwrap().mount(system, task, name);
        "i2s", ROOT, DEFAULT_MODE => |name| I2sHandle::new(I2sMock::new(&LINE)).mount(system, task, name);
        "led", ROOT, DEFAULT_MODE => |name| LedStripHandle::new(LedStripMock::new(
                led_strip::Configuration {
                    led_count: 1,
                    color_order: ColorOrder::Grb,
                    chip_type: ChipType::Ws2812,
                },
                &STRIP,
            )).unwrap().mount(system, task, name);
        "one_wire", ROOT, DEFAULT_MODE => |name| {
            OneWireHandle::new(MockBus::<0>::new([])).mount(system, task, name)
        };
        "pwm", ROOT, DEFAULT_MODE => |name| PwmHandle::new(&PWM, ChannelId::new(0)).unwrap().mount(system, task, name);
        "sensors", ROOT, DEFAULT_MODE => |name| SensorHandle::new(SensorMock::new(&[(Quantity::Temperature, [0; 3])], &CONNECTED)).mount(system, task, name);
        "uart", ROOT, DEFAULT_MODE => |name| {
            let [end, _] = UART.endpoints();
            mount_uart(system, task, name, end)
        };
        "usb", ROOT, DEFAULT_MODE => |name| UsbDeviceHandle::new(&USB).mount(system, task, name);
    }

    // Core defines the names of these nodes.
    let bus = alloc::boxed::Box::leak(alloc::boxed::Box::new(SpiMock::<1>::new(
        spi::BusCapabilities {
            max_frequency_hz: 1_000_000,
            modes: [true; 4],
            lsb_first: false,
        },
        [None],
    )));
    let configuration = spi::DeviceConfig::new(spi::Mode::Mode0, 1_000_000);
    mount_spi_device(system, task, 0, 1, bus, configuration)
        .await
        .unwrap();
    check_access(system, "/devices/spi/spi0.1", ROOT, DEFAULT_MODE).await;
    mount_real_time_clock(system, task, &CLOCK).await.unwrap();
    check_access(system, "/devices/time/real_time_clock", ROOT, 0o644).await;
}
