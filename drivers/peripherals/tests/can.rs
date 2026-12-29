#![cfg(all(target_os = "linux", feature = "can", feature = "vfs"))]
#![allow(
    clippy::disallowed_types,
    reason = "Wake uses the standard Arc on Linux"
)]

mod support;

use std::{
    pin::pin,
    sync::Arc,
    task::{Wake, Waker},
};

use device::can::{
    ABI_VERSION, ConfigurationAbi, FILTER_SOFTWARE_FALLBACK, FRAME_BIT_RATE_SWITCH, FRAME_EXTENDED,
    FRAME_FD, FRAME_REMOTE, FRAME_SIZE, FilterAbi, FiltersAbi, FrameAbi, GET_BUS_STATUS,
    GET_CAPABILITIES, GET_CONFIGURATION, MODE_LISTEN_ONLY, MODE_NORMAL, ModeAbi, RECOVER_BUS_OFF,
    SET_CONFIGURATION, SET_FILTERS, SET_MODE, STATE_BUS_OFF, STATE_ERROR_ACTIVE, VersionAbi,
};
use drivers_peripherals::{DeviceClass, can::CanHandle};
use file_system::{ReadyEvents, readiness::ReadinessWaiter};
use io_error::Kind;
use peripherals::can::{
    BusConfiguration, BusState, BusStatus, CanController, ClassicFrame, Frame, MockCanBus, Mode,
    StandardId,
};
use portable_atomic::{AtomicBool, Ordering};
use support::{initialize, open};

const CONFIGURATION: BusConfiguration = BusConfiguration {
    nominal_bit_rate: 500_000,
    data_bit_rate: None,
    mode: Mode::Normal,
};

fn version() -> VersionAbi {
    VersionAbi {
        version: ABI_VERSION,
        reserved: 0,
    }
}

fn bytes(flags: u16, identifier: u32, length: u8, data: &[u8]) -> [u8; FRAME_SIZE] {
    let mut frame = FrameAbi {
        version: ABI_VERSION,
        flags,
        identifier,
        length,
        reserved: [0; 3],
        data: [0; 64],
    };
    frame.data[..data.len()].copy_from_slice(data);
    let mut bytes = [0; FRAME_SIZE];
    frame.write_bytes(&mut bytes);
    bytes
}

#[derive(Default)]
struct WakeFlag(AtomicBool);

impl Wake for WakeFlag {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Release);
    }
}

#[task::test]
async fn vfs_transfers_one_frame_and_notifies_readiness() {
    let (task, vfs) = initialize().await;
    let bus = Box::leak(Box::new(MockCanBus::<2>::new()));
    for (index, name) in ["can0", "can1"].into_iter().enumerate() {
        CanHandle::new(bus.controller(index).unwrap(), CONFIGURATION)
            .unwrap()
            .mount(vfs, task, name)
            .await
            .unwrap();
    }
    let mut sender = open(vfs, task, "/devices/can/can0").await.unwrap();
    let mut receiver = open(vfs, task, "/devices/can/can1").await.unwrap();
    let readiness = receiver.as_synchronous_file_mut().readiness();
    let interests = ReadyEvents::READ | ReadyEvents::WRITE;
    let mut output = [0xff; FRAME_SIZE + 1];

    assert_eq!(readiness.events(interests), Ok((ReadyEvents::WRITE, true)));
    assert_eq!(receiver.read(&mut output).await, Err(Kind::WouldBlock));
    let wake_flag = Arc::new(WakeFlag::default());
    let waker = Waker::from(wake_flag.clone());
    let waiter = pin!(ReadinessWaiter::default());
    waiter.as_ref().register(&waker).unwrap();
    assert_eq!(
        readiness.events(ReadyEvents::READ),
        Ok((ReadyEvents::empty(), true))
    );

    let frame = bytes(FRAME_EXTENDED, 0x123_4567, 3, &[5, 6, 7]);
    assert_eq!(
        &frame[..15],
        &[1, 0, 1, 0, 0x67, 0x45, 0x23, 1, 3, 0, 0, 0, 5, 6, 7]
    );
    assert_eq!(sender.write(&frame).await, Ok(FRAME_SIZE));
    assert!(wake_flag.0.load(Ordering::Acquire));
    assert_eq!(readiness.events(interests), Ok((interests, true)));
    assert_eq!(
        receiver.read(&mut output[..FRAME_SIZE - 1]).await,
        Err(Kind::InvalidArgument)
    );
    assert_eq!(receiver.read(&mut output).await, Ok(FRAME_SIZE));
    assert_eq!(&output[..FRAME_SIZE], &frame);
    assert_eq!(output[FRAME_SIZE], 0xff);
    assert_eq!(readiness.events(interests), Ok((ReadyEvents::WRITE, true)));

    let remote = bytes(FRAME_REMOTE, 0x123, 8, &[0xff]);
    assert_eq!(sender.write(&remote).await, Ok(FRAME_SIZE));
    assert_eq!(receiver.read(&mut output).await, Ok(FRAME_SIZE));
    assert_eq!(&output[..FRAME_SIZE], &bytes(FRAME_REMOTE, 0x123, 8, &[]));
    assert_eq!(sender.write(&output).await, Err(Kind::InvalidArgument));

    for frame in [
        bytes(0, 0x800, 0, &[]),
        bytes(FRAME_EXTENDED, 0x2000_0000, 0, &[]),
        bytes(0, 0x123, 9, &[]),
        bytes(FRAME_BIT_RATE_SWITCH, 0x123, 0, &[]),
        bytes(FRAME_FD | FRAME_REMOTE, 0x123, 0, &[]),
        bytes(FRAME_FD, 0x123, 9, &[]),
    ] {
        assert_eq!(sender.write(&frame).await, Err(Kind::InvalidArgument));
    }
    let mut wrong_version = frame;
    wrong_version[0] = 2;
    assert_eq!(
        sender.write(&wrong_version).await,
        Err(Kind::InvalidArgument)
    );
    assert_eq!(
        sender.write(&bytes(FRAME_FD, 0x123, 64, &[])).await,
        Err(Kind::Unsupported)
    );
    assert_eq!(receiver.read(&mut output).await, Err(Kind::WouldBlock));
    sender.close(vfs).await.unwrap();
    receiver.close(vfs).await.unwrap();
}

#[task::test]
async fn controls_forward_configuration_filters_and_bus_status() {
    let (task, vfs) = initialize().await;
    let bus = Box::leak(Box::new(MockCanBus::<2, 2, 1>::new()));
    CanHandle::new(bus.controller(0).unwrap(), CONFIGURATION)
        .unwrap()
        .mount(vfs, task, "can0")
        .await
        .unwrap();
    let mut peer = bus.controller(1).unwrap();
    peer.open(CONFIGURATION).unwrap();

    let mut file = open(vfs, task, "/devices/can/can0").await.unwrap();
    let readiness = file.as_synchronous_file_mut().readiness();
    let capabilities = file.control(GET_CAPABILITIES, &version()).await.unwrap();
    assert_eq!((capabilities.classic, capabilities.fd), (1, 0));
    assert_eq!(
        (
            capabilities.hardware_filters,
            capabilities.software_filter_limit
        ),
        (0, 1)
    );

    let mut filters = FiltersAbi {
        version: ABI_VERSION,
        count: 1,
        ..FiltersAbi::default()
    };
    filters.filters[0] = FilterAbi {
        identifier: 0x123,
        mask: 0x7ff,
        ..FilterAbi::default()
    };
    assert_eq!(
        file.control(SET_FILTERS, &filters).await.unwrap().filtering,
        FILTER_SOFTWARE_FALLBACK
    );
    filters.count = 2;
    assert_eq!(
        file.control(SET_FILTERS, &filters).await,
        Err(Kind::Unsupported)
    );

    let configuration = ConfigurationAbi {
        version: ABI_VERSION,
        mode: MODE_NORMAL,
        nominal_bit_rate: 250_000,
        data_bit_rate: 0,
        reserved: 0,
    };
    file.control(SET_CONFIGURATION, &configuration)
        .await
        .unwrap();
    assert_eq!(
        file.control(GET_CONFIGURATION, &version()).await,
        Ok(configuration)
    );
    let unsupported = ConfigurationAbi {
        data_bit_rate: 500_000,
        ..configuration
    };
    assert_eq!(
        file.control(SET_CONFIGURATION, &unsupported).await,
        Err(Kind::Unsupported)
    );
    assert_eq!(
        file.control(GET_CONFIGURATION, &version()).await,
        Ok(configuration)
    );

    let mode = ModeAbi {
        version: ABI_VERSION,
        mode: MODE_LISTEN_ONLY,
        reserved: 0,
    };
    file.control(SET_MODE, &mode).await.unwrap();
    assert_eq!(
        readiness.events(ReadyEvents::WRITE),
        Ok((ReadyEvents::empty(), true))
    );
    assert_eq!(
        file.write(&bytes(0, 0x123, 0, &[])).await,
        Err(Kind::Unsupported)
    );

    peer.open(BusConfiguration {
        nominal_bit_rate: 250_000,
        ..CONFIGURATION
    })
    .unwrap();
    for identifier in [0x124, 0x123] {
        peer.try_transmit(&ClassicFrame::new(StandardId::new(identifier).unwrap(), &[]).unwrap())
            .unwrap();
    }
    let mut received = [0; FRAME_SIZE];
    assert_eq!(file.read(&mut received).await, Ok(FRAME_SIZE));
    assert_eq!(FrameAbi::from_bytes(&received).identifier, 0x123);
    assert_eq!(file.read(&mut received).await, Err(Kind::WouldBlock));

    bus.set_bus_status(
        0,
        BusStatus {
            state: BusState::BusOff,
            transmit_error_count: 256,
            receive_error_count: 128,
        },
    )
    .unwrap();
    let status = file.control(GET_BUS_STATUS, &version()).await.unwrap();
    assert_eq!(
        (
            status.state,
            status.transmit_error_count,
            status.receive_error_count
        ),
        (STATE_BUS_OFF, 256, 128)
    );
    let interests = ReadyEvents::READ | ReadyEvents::WRITE;
    assert_eq!(readiness.events(interests), Ok((ReadyEvents::ERROR, true)));
    assert_eq!(file.read(&mut received).await, Err(Kind::DeviceUnavailable));
    file.control(RECOVER_BUS_OFF, &version()).await.unwrap();
    assert_eq!(
        file.control(GET_BUS_STATUS, &version())
            .await
            .unwrap()
            .state,
        STATE_ERROR_ACTIVE
    );
    file.close(vfs).await.unwrap();
}
