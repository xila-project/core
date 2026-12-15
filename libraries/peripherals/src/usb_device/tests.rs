use embassy_usb::driver::{
    Bus, Direction, Endpoint, EndpointAddress, EndpointAllocError, EndpointConfig,
    EndpointDisabledError, EndpointError, EndpointIn, EndpointInfo, EndpointOut, Event, Speed,
    Unsupported,
};
use embassy_usb::{Config, EndpointOptions};

use super::{Builder, UsbDeviceClass, UsbDeviceController};

// Only the allocation path runs in this test. Any bus operation fails the test.
#[derive(Default)]
struct MockController {
    next_endpoint: usize,
}

impl MockController {
    fn allocate(&mut self, configuration: &EndpointConfig, direction: Direction) -> MockEndpoint {
        self.next_endpoint += 1;
        MockEndpoint(EndpointInfo::new(
            EndpointAddress::from_parts(self.next_endpoint, direction),
            configuration.ep_type,
            configuration.max_packet_size,
            configuration.interval,
        ))
    }
}

impl UsbDeviceController<'_> for MockController {
    type EndpointOut = MockEndpoint;
    type EndpointIn = MockEndpoint;
    type Bus = MockBus;

    fn max_speed(&self) -> Speed {
        Speed::Full
    }

    fn alloc_endpoint_out(
        &mut self,
        configuration: &EndpointConfig,
    ) -> Result<MockEndpoint, EndpointAllocError> {
        Ok(self.allocate(configuration, Direction::Out))
    }

    fn alloc_endpoint_in(
        &mut self,
        configuration: &EndpointConfig,
    ) -> Result<MockEndpoint, EndpointAllocError> {
        Ok(self.allocate(configuration, Direction::In))
    }

    fn start(self, control_max_packet_size: u16) -> MockBus {
        assert_eq!(self.next_endpoint, 2);
        assert_eq!(control_max_packet_size, 64);
        MockBus
    }
}

struct MockEndpoint(EndpointInfo);

impl Endpoint for MockEndpoint {
    fn info(&self) -> EndpointInfo {
        self.0
    }

    async fn wait_enabled(&mut self) {
        unreachable!()
    }

    fn is_enabled(&self) -> bool {
        false
    }

    async fn set_stalled(&mut self, _: bool) {
        unreachable!()
    }

    fn is_stalled(&self) -> bool {
        false
    }
}

impl EndpointIn for MockEndpoint {
    async fn write_transfer(&mut self, _: &[u8], _: bool) -> Result<(), EndpointError> {
        unreachable!()
    }
}

impl EndpointOut for MockEndpoint {
    async fn read_transfer(&mut self, _: &mut [u8]) -> Result<usize, EndpointError> {
        unreachable!()
    }
}

struct MockBus;

impl Bus for MockBus {
    async fn enable(&mut self) {
        unreachable!()
    }
    async fn disable(&mut self) {
        unreachable!()
    }
    async fn poll(&mut self) -> Event {
        unreachable!()
    }
    fn control_max_packet_size(&self) -> usize {
        64
    }
    async fn control_data_out(&mut self, _: &mut [u8]) -> Result<usize, EndpointError> {
        unreachable!()
    }
    async fn control_data_in(&mut self, _: &[u8], _: bool) -> Result<(), EndpointDisabledError> {
        unreachable!()
    }
    async fn control_accept(&mut self) {
        unreachable!()
    }
    async fn control_reject(&mut self) {
        unreachable!()
    }
    async fn control_accept_set_address(&mut self, _: u8) {
        unreachable!()
    }
    async fn endpoint_set_enabled(&mut self, _: EndpointAddress, _: bool) {
        unreachable!()
    }
    fn endpoint_is_enabled(&mut self, _: EndpointAddress) -> bool {
        false
    }
    async fn endpoint_set_stalled(&mut self, _: EndpointAddress, _: bool) {
        unreachable!()
    }
    fn endpoint_is_stalled(&mut self, _: EndpointAddress) -> bool {
        false
    }
    async fn remote_wakeup(&mut self) -> Result<(), Unsupported> {
        unreachable!()
    }
}

struct MockClass;

impl<'device, Controller: UsbDeviceController<'device>> UsbDeviceClass<'device, Controller>
    for MockClass
{
    type Registered = Controller::EndpointIn;

    fn register(self, builder: &mut Builder<'device, Controller>) -> Self::Registered {
        let mut function = builder.function(0xff, 0, 0);
        let mut interface = function.interface();
        let mut setting = interface.alt_setting(0xff, 0, 0, None);
        let mut options = EndpointOptions::new();
        options.max_packet_size = Some(64);
        setting.endpoint_bulk_in(None, options)
    }
}

#[test]
fn classes_register_endpoints_before_the_mock_controller_starts() {
    let mut configuration = Config::new(0x1209, 0x0001);
    configuration.max_packet_size_0 = 64;
    let (mut descriptors, mut bos, mut microsoft, mut control) =
        ([0; 128], [0; 16], [0; 16], [0; 64]);
    let mut builder = Builder::new(
        MockController::default(),
        configuration,
        &mut descriptors,
        &mut bos,
        &mut microsoft,
        &mut control,
    );

    let first = MockClass.register(&mut builder);
    let second = MockClass.register(&mut builder);
    assert_eq!(
        first.info().addr,
        EndpointAddress::from_parts(1, Direction::In)
    );
    assert_eq!(
        second.info().addr,
        EndpointAddress::from_parts(2, Direction::In)
    );
    let _device = builder.build();
}
