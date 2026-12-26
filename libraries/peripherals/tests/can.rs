#![cfg(feature = "mock")]

use peripherals::can::{
    AcceptanceFilter, BusConfiguration, BusState, BusStatus, CanController, ClassicFrame, Error,
    ErrorKind, ExtendedId, Filtering, Frame, MockCanBus, Mode, StandardId,
};

const NORMAL: BusConfiguration = BusConfiguration {
    nominal_bit_rate: 500_000,
    data_bit_rate: None,
    mode: Mode::Normal,
};

#[test]
fn three_nodes_transfer_frames_and_loopback_stays_local() {
    let bus = MockCanBus::<3, 2, 1>::new();
    let mut sender = bus.controller(0).unwrap();
    let mut receiver = bus.controller(1).unwrap();
    let mut listener = bus.controller(2).unwrap();

    sender.open(NORMAL).unwrap();
    receiver.open(NORMAL).unwrap();
    listener
        .open(BusConfiguration {
            mode: Mode::ListenOnly,
            ..NORMAL
        })
        .unwrap();
    let frame = ClassicFrame::new(StandardId::new(0x125).unwrap(), &[1, 2]).unwrap();
    sender.try_transmit(&frame).unwrap();
    assert_eq!(receiver.try_receive(), Ok(frame));
    assert_eq!(listener.try_receive(), Ok(frame));
    assert_eq!(sender.try_receive(), Err(nb::Error::WouldBlock));
    assert_eq!(
        listener.try_transmit(&frame),
        Err(Error::Unsupported.into())
    );
    assert!(!listener.readiness().write);

    receiver
        .open(BusConfiguration {
            mode: Mode::Loopback,
            ..NORMAL
        })
        .unwrap();
    let remote = ClassicFrame::new_remote(ExtendedId::MAX, 8).unwrap();
    receiver.try_transmit(&remote).unwrap();
    assert_eq!(receiver.try_receive(), Ok(remote));
    assert_eq!(remote.dlc(), 8);
    assert!(remote.data().is_empty());
    assert_eq!(receiver.fd_flags(&remote), None);
    assert_eq!(sender.try_receive(), Err(nb::Error::WouldBlock));
    assert_eq!(listener.try_receive(), Err(nb::Error::WouldBlock));
}

#[test]
fn filter_masks_include_the_identifier_format_and_survive_reconfiguration() {
    let bus = MockCanBus::<2, 2, 2>::new();
    let mut sender = bus.controller(0).unwrap();
    let mut receiver = bus.controller(1).unwrap();
    sender.open(NORMAL).unwrap();
    receiver.open(NORMAL).unwrap();

    let standard = AcceptanceFilter::Standard {
        identifier: StandardId::new(0x120).unwrap(),
        mask: StandardId::new(0x7f0).unwrap(),
    };
    let extended = AcceptanceFilter::Extended {
        identifier: ExtendedId::new(0x12_0000).unwrap(),
        mask: ExtendedId::new(0x1fff_0000).unwrap(),
    };
    assert_eq!(receiver.capabilities().hardware_filters, 0);
    assert_eq!(receiver.capabilities().software_filter_limit, 2);
    assert_eq!(
        receiver.set_filters(&[standard, extended]),
        Ok(Filtering::SoftwareFallback)
    );
    assert_eq!(
        receiver.set_filters(&[standard, extended, standard]),
        Err(Error::Unsupported)
    );
    receiver.open(NORMAL).unwrap();

    let match_standard = ClassicFrame::new(StandardId::new(0x12f).unwrap(), &[]).unwrap();
    let match_extended = ClassicFrame::new(ExtendedId::new(0x12_3456).unwrap(), &[]).unwrap();
    let wrong_format = ClassicFrame::new(ExtendedId::new(0x12f).unwrap(), &[]).unwrap();
    let wrong_identifier = ClassicFrame::new(StandardId::new(0x130).unwrap(), &[]).unwrap();
    for frame in [
        wrong_format,
        match_standard,
        wrong_identifier,
        match_extended,
    ] {
        sender.try_transmit(&frame).unwrap();
    }
    assert_eq!(receiver.try_receive(), Ok(match_standard));
    assert_eq!(receiver.try_receive(), Ok(match_extended));
    assert_eq!(receiver.try_receive(), Err(nb::Error::WouldBlock));

    assert_eq!(receiver.set_filters(&[]), Ok(Filtering::Unfiltered));
    sender.try_transmit(&wrong_format).unwrap();
    assert_eq!(receiver.try_receive(), Ok(wrong_format));
}

#[test]
fn open_rejects_invalid_configuration_and_reserves_the_node() {
    let bus = MockCanBus::<2>::new();
    let mut controller = bus.controller(0).unwrap();
    let mut other = bus.controller(0).unwrap();
    assert!(bus.controller(2).is_none());
    assert_eq!(controller.try_receive(), Err(Error::Closed.into()));
    assert_eq!(
        controller.open(BusConfiguration {
            nominal_bit_rate: 0,
            ..NORMAL
        }),
        Err(Error::InvalidArgument)
    );
    assert_eq!(
        controller.open(BusConfiguration {
            data_bit_rate: Some(1_000_000),
            ..NORMAL
        }),
        Err(Error::Unsupported)
    );
    controller.open(NORMAL).unwrap();
    assert_eq!(other.open(NORMAL), Err(Error::Busy));
    drop(controller);
    other.open(NORMAL).unwrap();
    assert!(!other.readiness().read);
}

#[test]
fn receive_overrun_and_bus_off_have_distinct_errors() {
    let bus = MockCanBus::<2, 1>::new();
    let mut sender = bus.controller(0).unwrap();
    let mut receiver = bus.controller(1).unwrap();
    sender.open(NORMAL).unwrap();
    receiver.open(NORMAL).unwrap();
    let first = ClassicFrame::new(StandardId::ZERO, &[1]).unwrap();
    let second = ClassicFrame::new(StandardId::ZERO, &[2]).unwrap();
    sender.try_transmit(&first).unwrap();
    sender.try_transmit(&second).unwrap();
    assert!(receiver.readiness().error);
    assert_eq!(
        receiver.try_receive(),
        Err(Error::Bus(ErrorKind::Overrun).into())
    );
    assert_eq!(receiver.try_receive(), Ok(first));
    assert_eq!(receiver.try_receive(), Err(nb::Error::WouldBlock));

    let status = BusStatus {
        state: BusState::BusOff,
        transmit_error_count: 256,
        receive_error_count: 128,
    };
    bus.set_bus_status(0, status).unwrap();
    assert_eq!(sender.bus_status(), Ok(status));
    assert_eq!(sender.try_transmit(&first), Err(Error::BusOff.into()));
    assert!(sender.readiness().error);
    assert!(!sender.readiness().write);
    sender.recover_bus_off().unwrap();
    assert_eq!(sender.bus_status().unwrap().state, BusState::ErrorActive);
    sender.try_transmit(&first).unwrap();
    assert_eq!(receiver.try_receive(), Ok(first));
}
