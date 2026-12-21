#![cfg(all(target_os = "linux", feature = "sensor", feature = "vfs"))]

mod support;

use device::sensor::{
    self, ABI_VERSION, GET_CAPABILITIES, QuantityAbi, READING_SIZE, SELECT_QUANTITY,
};
use drivers_peripherals::sensor::mount_sensor;
use file_system::{AccessFlags, Flags};
use io_error::Kind;
use peripherals::sensor::{Quantity, SensorMock};
use portable_atomic::{AtomicBool, Ordering};
use support::{initialize, open};
use virtual_file_system::File;

const PATH: &str = "/devices/sensors/test";

fn request(quantity: u8) -> QuantityAbi {
    QuantityAbi {
        version: ABI_VERSION,
        quantity,
        reserved: 0,
    }
}

#[task::test]
async fn read_every_quantity_through_a_read_only_descriptor() {
    static CONNECTED: AtomicBool = AtomicBool::new(true);
    static CHANNELS: &[(Quantity, i32)] = &[
        (Quantity::Temperature, -15_250),
        (Quantity::RelativeHumidity, 51_000),
        (Quantity::Pressure, 101_325_000),
        (Quantity::AccelerationX, -1000),
        (Quantity::AccelerationY, 2000),
        (Quantity::AccelerationZ, 9807),
        (Quantity::AngularVelocityX, -500),
        (Quantity::AngularVelocityY, 250),
        (Quantity::AngularVelocityZ, 750),
    ];
    let (task, system) = initialize().await;
    mount_sensor(system, task, "test", SensorMock::new(CHANNELS, &CONNECTED))
        .await
        .unwrap();
    let mut file = File::open(
        system,
        task,
        PATH,
        Flags::new(AccessFlags::Read, None, None),
    )
    .await
    .unwrap();
    let cases = [
        (sensor::TEMPERATURE, sensor::DEGREE_CELSIUS),
        (sensor::RELATIVE_HUMIDITY, sensor::PERCENT),
        (sensor::PRESSURE, sensor::PASCAL),
        (sensor::ACCELERATION_X, sensor::METRE_PER_SECOND_SQUARED),
        (sensor::ACCELERATION_Y, sensor::METRE_PER_SECOND_SQUARED),
        (sensor::ACCELERATION_Z, sensor::METRE_PER_SECOND_SQUARED),
        (sensor::ANGULAR_VELOCITY_X, sensor::RADIAN_PER_SECOND),
        (sensor::ANGULAR_VELOCITY_Y, sensor::RADIAN_PER_SECOND),
        (sensor::ANGULAR_VELOCITY_Z, sensor::RADIAN_PER_SECOND),
    ];
    for (index, (quantity, unit)) in cases.into_iter().enumerate() {
        let input = request(quantity);
        let limits = file.control(GET_CAPABILITIES, &input).await.unwrap();
        assert_eq!(
            limits,
            sensor::CapabilitiesAbi {
                version: 1,
                quantity,
                unit,
                scale: 1000,
                reserved: 0,
                minimum_rate_millihertz: 0,
                maximum_rate_millihertz: 1000,
            }
        );
        assert_eq!(file.control(SELECT_QUANTITY, &input).await, Ok(limits));
        let mut bytes = [0xff; READING_SIZE + 1];
        assert_eq!(file.read(&mut bytes).await, Ok(16));
        assert_eq!(bytes[..4], [1, 0, quantity, 0]);
        assert_eq!(bytes[4..8], CHANNELS[index].1.to_le_bytes());
        assert_eq!(bytes[8..16], ((index as u64 + 1) * 1_000_000).to_le_bytes());
        assert_eq!(bytes[16], 0xff);
    }
    file.close(system).await.unwrap();
}

#[task::test]
async fn failed_requests_and_reads_preserve_the_selection_and_sample() {
    static CONNECTED: AtomicBool = AtomicBool::new(true);
    let (task, system) = initialize().await;
    let controller = SensorMock::new(&[(Quantity::Temperature, -100)], &CONNECTED);
    mount_sensor(system, task, "test", controller)
        .await
        .unwrap();
    let mut file = open(system, task, PATH).await.unwrap();
    let input = request(sensor::TEMPERATURE);
    file.control(GET_CAPABILITIES, &input).await.unwrap();
    let mut bytes = [0xff; READING_SIZE];
    assert_eq!(file.read(&mut bytes).await, Err(Kind::InvalidState));
    file.control(SELECT_QUANTITY, &input).await.unwrap();
    let absent = request(sensor::PRESSURE);
    assert_eq!(
        file.control(GET_CAPABILITIES, &absent).await,
        Err(Kind::Unsupported)
    );
    assert_eq!(
        file.control(SELECT_QUANTITY, &absent).await,
        Err(Kind::Unsupported)
    );
    for malformed in [
        request(255),
        QuantityAbi {
            version: 0,
            ..input
        },
        QuantityAbi {
            reserved: 1,
            ..input
        },
    ] {
        assert_eq!(
            file.control(SELECT_QUANTITY, &malformed).await,
            Err(Kind::InvalidArgument)
        );
    }
    assert_eq!(file.write(&[1]).await, Err(Kind::Unsupported));
    assert_eq!(
        file.read(&mut bytes[..15]).await,
        Err(Kind::InvalidArgument)
    );
    CONNECTED.store(false, Ordering::Relaxed);
    assert_eq!(file.read(&mut bytes).await, Err(Kind::DeviceUnavailable));
    assert_eq!(bytes, [0xff; READING_SIZE]);
    CONNECTED.store(true, Ordering::Relaxed);
    assert_eq!(file.read(&mut bytes).await, Ok(16));
    assert_eq!(bytes[2], sensor::TEMPERATURE);
    assert_eq!(bytes[8..], 1_000_000u64.to_le_bytes());
    file.close(system).await.unwrap();
}

#[task::test]
async fn two_readers_share_one_opening_until_the_last_close() {
    static CONNECTED: AtomicBool = AtomicBool::new(true);
    let (task, system) = initialize().await;
    let controller = SensorMock::new(&[(Quantity::Pressure, 100_000_000)], &CONNECTED);
    mount_sensor(system, task, "test", controller)
        .await
        .unwrap();
    let mut first = open(system, task, PATH).await.unwrap();
    let mut second = first.duplicate().await.unwrap();
    first
        .control(SELECT_QUANTITY, &request(sensor::PRESSURE))
        .await
        .unwrap();
    let mut bytes = [0; READING_SIZE];
    assert_eq!(first.read(&mut bytes).await, Ok(16));
    first.close(system).await.unwrap();
    assert_eq!(
        open(system, task, PATH).await.err(),
        Some(Kind::ResourceBusy)
    );
    assert_eq!(second.read(&mut bytes).await, Ok(16));
    assert_eq!(bytes[2], sensor::PRESSURE);
    assert_eq!(bytes[8..], 2_000_000u64.to_le_bytes());
    second.close(system).await.unwrap();
    let mut next = open(system, task, PATH).await.unwrap();
    assert_eq!(next.read(&mut bytes).await, Err(Kind::InvalidState));
    next.close(system).await.unwrap();
}
