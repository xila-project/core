#![cfg(all(target_os = "linux", feature = "adc"))]

//! ADC device nodes: a simulated converter is mounted as `/devices/adc/adc0`
//! and driven through the VFS `File` API and control commands.

extern crate alloc;

mod support;

use device::adc::{
    ABI_VERSION, GET_INFO, InfoAbi, MillivoltsAbi, READ_MILLIVOLTS, SELECT_CHANNEL,
    SelectChannelAbi, VersionAbi,
};
use drivers_peripherals::adc::mount_adc;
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
    mount_adc(vfs, task, "adc0", adc).await.unwrap();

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
    mount_adc(vfs, task, "adc1", adc).await.unwrap();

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
    mount_adc(vfs, task, "adc2", adc).await.unwrap();

    let mut file = open(vfs, task, "/devices/adc/adc2").await.unwrap();

    let info = file.control(GET_INFO, &version()).await.unwrap();
    assert_eq!(info.reference_present, 0);
    assert_eq!(info.reference_millivolts, 0);
    assert_eq!(info.resolution_bits, 10);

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
    mount_adc(vfs, task, "adc3", adc).await.unwrap();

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
    mount_adc(vfs, task, "adc4", adc).await.unwrap();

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
    mount_adc(vfs, task, "calibrated", Calibrated)
        .await
        .unwrap();
    let mut file = open(vfs, task, "/devices/adc/calibrated").await.unwrap();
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
