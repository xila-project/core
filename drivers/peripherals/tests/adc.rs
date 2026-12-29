#![cfg(all(target_os = "linux", feature = "adc"))]

//! ADC device nodes: a simulated converter is mounted as `/devices/adc/adc0`
//! and driven through the VFS `File` API and control commands.

extern crate alloc;

mod support;

use device::adc::{
    ABI_VERSION, GET_INFO, InfoAbi, MillivoltsAbi, READ_MILLIVOLTS, SELECT_CHANNEL,
    SelectChannelAbi, VersionAbi,
};
use drivers_peripherals::{DeviceClass, adc::AdcHandle};
use io_error::Kind;
use peripherals::adc::AdcMock;
use support::{initialize, open};

fn version() -> VersionAbi {
    VersionAbi {
        version: ABI_VERSION,
        reserved: 0,
    }
}

fn select(channel: u8) -> SelectChannelAbi {
    SelectChannelAbi {
        version: ABI_VERSION,
        channel,
        reserved: 0,
    }
}

#[task::test]
async fn plain_read_returns_selected_channel_as_little_endian_u16() {
    let (task, vfs) = initialize().await;

    // Channel 2 holds 0xFFFF, which 12-bit resolution clamps to 0x0FFF.
    let adc = AdcMock::<3>::new(12, Some(3300), [0x0123, 0x0800, 0xFFFF]);
    AdcHandle::new(adc).mount(vfs, task, "adc0").await.unwrap();

    let mut file = open(vfs, task, "/devices/adc/adc0").await.unwrap();

    // Channel 0 is selected by default.
    let mut buffer = [0u8; 4];
    assert_eq!(file.read(&mut buffer).await.unwrap(), 2);
    assert_eq!(&buffer[..2], &0x0123u16.to_le_bytes());

    file.control(SELECT_CHANNEL, &select(2)).await.unwrap();
    assert_eq!(file.read(&mut buffer).await.unwrap(), 2);
    assert_eq!(&buffer[..2], &[0xFF, 0x0F]);

    // A plain read needs room for one sample.
    assert_eq!(
        file.read(&mut buffer[..1]).await.err(),
        Some(Kind::InvalidArgument)
    );

    // Plain writes are not supported on an ADC.
    assert_eq!(file.write(b"x").await.err(), Some(Kind::Unsupported));

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn info_and_millivolts_use_the_converter_reference() {
    let (task, vfs) = initialize().await;

    let adc = AdcMock::<3>::new(12, Some(3300), [0x0800, 0x0000, 0xFFFF]);
    AdcHandle::new(adc).mount(vfs, task, "adc1").await.unwrap();

    let mut file = open(vfs, task, "/devices/adc/adc1").await.unwrap();

    assert_eq!(
        file.control(GET_INFO, &version()).await.unwrap(),
        InfoAbi {
            version: ABI_VERSION,
            channels: 3,
            resolution_bits: 12,
            reference_millivolts: 3300,
            reference_present: 1,
            reserved: [0; 3],
        }
    );

    assert_ne!(
        file.control(device::adc::GET_CAPABILITIES, &version())
            .await
            .unwrap()
            .flags
            & device::adc::MILLIVOLTS,
        0
    );

    // 2048 / 4095 of 3300 mV, rounded down.
    assert_eq!(
        file.control(READ_MILLIVOLTS, &version()).await.unwrap(),
        MillivoltsAbi {
            version: ABI_VERSION,
            reserved: 0,
            millivolts: 1650,
        }
    );

    file.control(SELECT_CHANNEL, &select(2)).await.unwrap();
    assert_eq!(
        file.control(READ_MILLIVOLTS, &version())
            .await
            .unwrap()
            .millivolts,
        3300
    );

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn converter_without_reference_reports_it_and_refuses_millivolts() {
    let (task, vfs) = initialize().await;

    let adc = AdcMock::<1>::new(10, None, [512]);
    AdcHandle::new(adc).mount(vfs, task, "adc2").await.unwrap();

    let mut file = open(vfs, task, "/devices/adc/adc2").await.unwrap();

    let info = file.control(GET_INFO, &version()).await.unwrap();
    assert_eq!(info.reference_present, 0);
    assert_eq!(info.reference_millivolts, 0);
    assert_eq!(info.resolution_bits, 10);
    assert_eq!(
        file.control(device::adc::GET_CAPABILITIES, &version())
            .await
            .unwrap()
            .flags
            & device::adc::MILLIVOLTS,
        0
    );

    assert_eq!(
        file.control(READ_MILLIVOLTS, &version()).await.err(),
        Some(Kind::Unsupported)
    );

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn invalid_channel_and_bad_abi_are_rejected_and_keep_selection() {
    let (task, vfs) = initialize().await;

    let adc = AdcMock::<2>::new(12, Some(3300), [0x0111, 0x0222]);
    AdcHandle::new(adc).mount(vfs, task, "adc3").await.unwrap();

    let mut file = open(vfs, task, "/devices/adc/adc3").await.unwrap();

    assert_eq!(
        file.control(SELECT_CHANNEL, &select(2)).await.err(),
        Some(Kind::InvalidArgument)
    );
    let mut buffer = [0u8; 2];
    file.read(&mut buffer).await.unwrap();
    assert_eq!(buffer, 0x0111u16.to_le_bytes(), "selection must not change");

    let wrong_version = SelectChannelAbi {
        version: 2,
        ..select(1)
    };
    assert_eq!(
        file.control(SELECT_CHANNEL, &wrong_version).await.err(),
        Some(Kind::InvalidArgument)
    );
    let dirty_reserved = SelectChannelAbi {
        reserved: 1,
        ..select(1)
    };
    assert_eq!(
        file.control(SELECT_CHANNEL, &dirty_reserved).await.err(),
        Some(Kind::InvalidArgument)
    );
    assert_eq!(
        file.control(
            GET_INFO,
            &VersionAbi {
                version: 2,
                reserved: 0,
            }
        )
        .await
        .err(),
        Some(Kind::InvalidArgument)
    );

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn second_open_of_the_same_node_is_busy() {
    let (task, vfs) = initialize().await;

    let adc = AdcMock::<1>::new(12, Some(3300), [0]);
    AdcHandle::new(adc).mount(vfs, task, "adc4").await.unwrap();

    let first = open(vfs, task, "/devices/adc/adc4").await.unwrap();
    assert_eq!(
        open(vfs, task, "/devices/adc/adc4").await.err(),
        Some(Kind::ResourceBusy)
    );

    first.close(vfs).await.unwrap();
    open(vfs, task, "/devices/adc/adc4")
        .await
        .unwrap()
        .close(vfs)
        .await
        .unwrap();
}

#[task::test]
async fn calibrated_voltage_uses_the_selected_channel_without_changing_raw_reads() {
    struct Calibrated;

    impl peripherals::adc::AdcController for Calibrated {
        fn channel_count(&self) -> u8 {
            2
        }

        fn resolution_bits(&self) -> u8 {
            12
        }

        fn reference_millivolts(&self) -> Option<u32> {
            None
        }

        fn capabilities(&self) -> peripherals::adc::Capabilities {
            peripherals::adc::Capabilities {
                calibrated_voltage: true,
                ..Default::default()
            }
        }

        fn read_raw(&mut self, _: u8) -> Result<u16, peripherals::adc::Error> {
            Ok(0x0123)
        }

        fn read_millivolts(&mut self, channel: u8) -> Result<u32, peripherals::adc::Error> {
            match channel {
                1 => Ok(874),
                _ => Err(peripherals::adc::Error::Other),
            }
        }
    }

    let (task, vfs) = initialize().await;
    AdcHandle::new(Calibrated)
        .mount(vfs, task, "calibrated")
        .await
        .unwrap();
    let mut file = open(vfs, task, "/devices/adc/calibrated").await.unwrap();
    let flags = file
        .control(device::adc::GET_CAPABILITIES, &version())
        .await
        .unwrap()
        .flags;
    assert_ne!(flags & device::adc::MILLIVOLTS, 0);
    assert_eq!(
        file.control(GET_INFO, &version())
            .await
            .unwrap()
            .reference_present,
        0
    );
    assert_eq!(
        file.control(READ_MILLIVOLTS, &version()).await.err(),
        Some(Kind::InputOutput)
    );
    file.control(SELECT_CHANNEL, &select(1)).await.unwrap();
    assert_eq!(
        file.control(READ_MILLIVOLTS, &version())
            .await
            .unwrap()
            .millivolts,
        874
    );
    let mut bytes = [0; 2];
    assert_eq!(file.read(&mut bytes).await.unwrap(), 2);
    assert_eq!(bytes, 0x0123u16.to_le_bytes());
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn configure_and_reserve_until_release_or_close() {
    use device::adc::{self, CONFIGURE, GET_CAPABILITIES, RELEASE_CHANNEL, RESERVE_CHANNEL};
    let (task, vfs) = initialize().await;
    AdcHandle::new(AdcMock::new(12, None, [7, 4095]))
        .mount(vfs, task, "settings")
        .await
        .unwrap();
    let path = "/devices/adc/settings";
    let mut file = open(vfs, task, path).await.unwrap();
    let flags = file
        .control(GET_CAPABILITIES, &version())
        .await
        .unwrap()
        .flags;
    // No fixed reference and no calibration: READ_MILLIVOLTS is unavailable.
    assert_eq!(
        flags & !adc::BUFFERED_SAMPLING,
        adc::REFERENCE | adc::RESOLUTION | adc::RESERVATION
    );
    assert_eq!(
        file.control(READ_MILLIVOLTS, &version()).await.err(),
        Some(Kind::Unsupported)
    );
    assert_eq!(
        flags & adc::BUFFERED_SAMPLING != 0,
        cfg!(feature = "buffered-sampling")
    );
    let request = adc::ConfigurationAbi {
        version: ABI_VERSION,
        resolution_bits: 10,
        reference_millivolts: 1800,
        attenuation_tenths_decibel: adc::KEEP_ATTENUATION,
    };
    let unsupported = adc::ConfigurationAbi {
        attenuation_tenths_decibel: 0,
        ..request
    };
    assert_eq!(
        file.control(CONFIGURE, &unsupported).await.err(),
        Some(Kind::Unsupported)
    );
    let initial = file.control(GET_INFO, &version()).await.unwrap();
    assert_eq!(initial.resolution_bits, 12);
    let info = file.control(CONFIGURE, &request).await.unwrap();
    // A configured reference makes millivolts available until close.
    let flags = file
        .control(GET_CAPABILITIES, &version())
        .await
        .unwrap()
        .flags;
    assert_ne!(flags & adc::MILLIVOLTS, 0);
    assert_eq!(
        (info.resolution_bits, info.reference_millivolts),
        (10, 1800)
    );
    file.control(RESERVE_CHANNEL, &select(1)).await.unwrap();
    assert_eq!(
        file.control(SELECT_CHANNEL, &select(0)).await.err(),
        Some(Kind::ResourceBusy)
    );
    assert_eq!(
        file.control(READ_MILLIVOLTS, &version())
            .await
            .unwrap()
            .millivolts,
        1800
    );
    file.control(RELEASE_CHANNEL, &version()).await.unwrap();
    file.control(RESERVE_CHANNEL, &select(1)).await.unwrap();
    file.close(vfs).await.unwrap();
    let mut file = open(vfs, task, path).await.unwrap();
    assert_eq!(file.control(GET_INFO, &version()).await.unwrap(), initial);
    file.control(RESERVE_CHANNEL, &select(0)).await.unwrap();
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn batch_reads_keep_whole_samples_and_reset_on_close() {
    use device::adc::{SET_SAMPLING, SamplingAbi};
    let (task, vfs) = initialize().await;
    AdcHandle::new(AdcMock::new(12, None, [0x234]))
        .mount(vfs, task, "batch")
        .await
        .unwrap();
    let path = "/devices/adc/batch";
    let mut file = open(vfs, task, path).await.unwrap();
    let request = SamplingAbi {
        version: ABI_VERSION,
        samples: 3,
        reserved: 0,
    };
    let result = file.control(SET_SAMPLING, &request).await;
    if cfg!(feature = "buffered-sampling") {
        result.unwrap();
        for samples in [0, 17] {
            assert_eq!(
                file.control(SET_SAMPLING, &SamplingAbi { samples, ..request })
                    .await
                    .err(),
                Some(Kind::InvalidArgument)
            );
        }
        let mut bytes = [0; 8];
        assert_eq!(file.read(&mut bytes).await.unwrap(), 6);
        assert_eq!(bytes, [0x34, 2, 0x34, 2, 0x34, 2, 0, 0]);
        assert_eq!(file.read(&mut bytes[..5]).await.unwrap(), 4);
    } else {
        assert_eq!(result.err(), Some(Kind::Unsupported));
    }
    file.close(vfs).await.unwrap();
    let mut file = open(vfs, task, path).await.unwrap();
    assert_eq!(file.read(&mut [0; 8]).await.unwrap(), 2);
    file.close(vfs).await.unwrap();
}

#[task::test]
#[allow(
    clippy::disallowed_types,
    reason = "Wake requires the standard Arc on Linux"
)]
async fn queued_samples_wake_a_reader_and_preserve_conversion_errors() {
    use device::adc::{RELEASE_CHANNEL, RESERVE_CHANNEL, SET_SAMPLING, SamplingAbi};
    use file_system::{ReadyEvents, readiness::ReadinessWaiter};
    use peripherals::adc::{AdcController, Error};
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex, OnceLock},
        task::{Wake, Waker},
    };
    static QUEUE: Mutex<VecDeque<Result<u16, Error>>> = Mutex::new(VecDeque::new());
    static NOTIFY: OnceLock<fn()> = OnceLock::new();
    struct Queued;
    impl AdcController for Queued {
        fn channel_count(&self) -> u8 {
            2
        }
        fn resolution_bits(&self) -> u8 {
            12
        }
        fn reference_millivolts(&self) -> Option<u32> {
            None
        }
        fn set_readiness_callback(&mut self, notify: fn()) {
            NOTIFY.set(notify).unwrap();
        }
        fn sample_ready(&self, _: u8) -> bool {
            !QUEUE.lock().unwrap().is_empty()
        }
        fn read_raw(&mut self, _: u8) -> Result<u16, Error> {
            let mut queue = QUEUE.lock().unwrap();
            queue.pop_front().unwrap_or(Err(Error::Busy))
        }
        fn reserve(&mut self, channel: u8) -> Result<(), Error> {
            if channel == 0 {
                Err(Error::Busy)
            } else {
                Ok(())
            }
        }
    }
    struct Signal(std::sync::mpsc::Sender<()>);
    impl Wake for Signal {
        fn wake(self: Arc<Self>) {
            self.0.send(()).unwrap();
        }
    }
    let (task, vfs) = initialize().await;
    AdcHandle::new(Queued)
        .mount(vfs, task, "queue")
        .await
        .unwrap();
    let mut file = open(vfs, task, "/devices/adc/queue").await.unwrap();
    let busy = Err(Kind::ResourceBusy);
    assert_eq!(file.control(RESERVE_CHANNEL, &select(0)).await, busy);
    file.control(RESERVE_CHANNEL, &select(1)).await.unwrap();
    assert_eq!(file.control(RESERVE_CHANNEL, &select(1)).await, busy);
    let probe = file.as_synchronous_file_mut().readiness();
    let mut bytes = [0; 6];
    assert_eq!(
        probe.events(ReadyEvents::WRITE),
        Ok((ReadyEvents::WRITE, true))
    );
    assert_eq!(file.read(&mut bytes).await, Err(Kind::WouldBlock));
    let (sender, receiver) = std::sync::mpsc::channel();
    let waiter = core::pin::pin!(ReadinessWaiter::default());
    let waker = Waker::from(Arc::new(Signal(sender)));
    waiter.as_ref().register(&waker).unwrap();
    let read = || probe.events(ReadyEvents::READ);
    assert_eq!(read(), Ok((ReadyEvents::empty(), true)));
    let samples = [Ok(7), Ok(9), Err(Error::Other)];
    QUEUE.lock().unwrap().extend(samples);
    NOTIFY.get().unwrap()();
    receiver.try_recv().unwrap();
    assert_eq!(read(), Ok((ReadyEvents::READ, true)));
    if cfg!(feature = "buffered-sampling") {
        let batch = SamplingAbi {
            version: ABI_VERSION,
            samples: 3,
            reserved: 0,
        };
        file.control(SET_SAMPLING, &batch).await.unwrap();
        assert_eq!(file.read(&mut bytes).await, Ok(4));
        assert_eq!(bytes, [7, 0, 9, 0, 0, 0]);
        assert_eq!(read(), Ok((ReadyEvents::READ, true)));
        assert_eq!(file.read(&mut bytes).await, Err(Kind::InputOutput));
        assert_eq!(read(), Ok((ReadyEvents::empty(), true)));
        // A new selection or reservation drops a stored error.
        for release in [false, true] {
            QUEUE.lock().unwrap().extend([Ok(7), Err(Error::Other)]);
            assert_eq!(file.read(&mut bytes).await, Ok(2));
            if release {
                file.control(RELEASE_CHANNEL, &version()).await.unwrap();
                file.control(RESERVE_CHANNEL, &select(1)).await.unwrap();
            } else {
                file.control(SELECT_CHANNEL, &select(1)).await.unwrap();
            }
            assert_eq!(file.read(&mut bytes).await, Err(Kind::WouldBlock));
        }
    }
    file.close(vfs).await.unwrap();
}
