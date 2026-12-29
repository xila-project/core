#![cfg(all(target_os = "linux", feature = "sensor", feature = "vfs"))]

mod support;

use device::sensor::{
    self, ABI_VERSION, CapabilitiesAbi, GET_CAPABILITIES, QuantityAbi, READING_SIZE,
    SELECT_QUANTITY,
};
use drivers_peripherals::{DeviceClass, sensor::SensorHandle};
use file_system::{AccessFlags, Flags, ReadyEvents, readiness::ReadinessWaiter};
use io_error::Kind;
use peripherals::sensor::{Error, Quantity, Sample, SamplingLimits, Sensor, SensorMock};
use portable_atomic::{AtomicBool, AtomicU32, Ordering};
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

/// The record that the node must write.
fn record(
    quantity: u8,
    exponent: i8,
    values: [i32; 3],
    timestamp_microseconds: u64,
) -> [u8; READING_SIZE] {
    let mut bytes = [0; READING_SIZE];
    bytes[0] = 1;
    bytes[2] = quantity;
    bytes[3] = exponent.cast_unsigned();
    bytes[4..8].copy_from_slice(&values[0].to_le_bytes());
    bytes[8..12].copy_from_slice(&values[1].to_le_bytes());
    bytes[12..16].copy_from_slice(&values[2].to_le_bytes());
    bytes[16..].copy_from_slice(&timestamp_microseconds.to_le_bytes());
    bytes
}

#[task::test]
async fn read_every_quantity_through_a_read_only_descriptor() {
    static CONNECTED: AtomicBool = AtomicBool::new(true);
    // The scalar quantities hold extra values, which the node must not report.
    static CHANNELS: &[(Quantity, [i32; 3])] = &[
        (Quantity::Temperature, [-15_250, 7, 8]),
        (Quantity::RelativeHumidity, [51_000, 7, 8]),
        (Quantity::Pressure, [101_325_000, 7, 8]),
        (Quantity::Acceleration, [i32::MIN, -1, i32::MAX]),
        (Quantity::AngularVelocity, [-500, 250, 750]),
    ];
    let (task, system) = initialize().await;
    SensorHandle::new(SensorMock::new(CHANNELS, &CONNECTED))
        .mount(system, task, "test")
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
        (
            sensor::TEMPERATURE,
            sensor::DEGREE_CELSIUS,
            -3,
            [-15_250, 0, 0],
        ),
        (
            sensor::RELATIVE_HUMIDITY,
            sensor::PERCENT,
            -3,
            [51_000, 0, 0],
        ),
        (sensor::PRESSURE, sensor::PASCAL, -3, [101_325_000, 0, 0]),
        (
            sensor::ACCELERATION,
            sensor::METRE_PER_SECOND_SQUARED,
            -6,
            [i32::MIN, -1, i32::MAX],
        ),
        (
            sensor::ANGULAR_VELOCITY,
            sensor::RADIAN_PER_SECOND,
            -6,
            [-500, 250, 750],
        ),
    ];
    for (second, (quantity, unit, exponent, values)) in (1..).zip(cases) {
        let input = request(quantity);
        let limits = file.control(GET_CAPABILITIES, &input).await.unwrap();
        assert_eq!(
            limits,
            CapabilitiesAbi {
                version: 1,
                quantity,
                unit,
                exponent,
                reserved: [0; 3],
                minimum_rate_millihertz: 0,
                maximum_rate_millihertz: 1000,
            }
        );
        assert_eq!(file.control(SELECT_QUANTITY, &input).await, Ok(limits));
        let mut bytes = [0xff; READING_SIZE + 1];
        assert_eq!(file.read(&mut bytes).await, Ok(24));
        assert_eq!(
            bytes[..24],
            record(quantity, exponent, values, second * 1_000_000)
        );
        assert_eq!(bytes[24], 0xff);
    }
    file.close(system).await.unwrap();
}

#[task::test]
async fn failed_requests_and_reads_preserve_the_selection_and_sample() {
    static CONNECTED: AtomicBool = AtomicBool::new(true);
    static CHANNELS: &[(Quantity, [i32; 3])] = &[
        (Quantity::Temperature, [-100, 0, 0]),
        (Quantity::Pressure, [100, 0, 0]),
    ];
    let (task, system) = initialize().await;
    SensorHandle::new(SensorMock::new(CHANNELS, &CONNECTED))
        .mount(system, task, "test")
        .await
        .unwrap();
    let mut file = open(system, task, PATH).await.unwrap();
    let input = request(sensor::TEMPERATURE);
    file.control(GET_CAPABILITIES, &input).await.unwrap();
    let mut bytes = [0xff; READING_SIZE];
    assert_eq!(file.read(&mut bytes).await, Err(Kind::InvalidState));
    file.control(SELECT_QUANTITY, &input).await.unwrap();
    // A query of another supported quantity does not select it.
    file.control(GET_CAPABILITIES, &request(sensor::PRESSURE))
        .await
        .unwrap();
    // An absent quantity and unknown identifiers give the same error.
    for quantity in [sensor::ACCELERATION, 6, 255] {
        for command in [
            file.control(GET_CAPABILITIES, &request(quantity)).await,
            file.control(SELECT_QUANTITY, &request(quantity)).await,
        ] {
            assert_eq!(command, Err(Kind::Unsupported));
        }
    }
    for malformed in [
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
        file.read(&mut bytes[..23]).await,
        Err(Kind::InvalidArgument)
    );
    CONNECTED.store(false, Ordering::Relaxed);
    assert_eq!(file.read(&mut bytes).await, Err(Kind::DeviceUnavailable));
    assert_eq!(bytes, [0xff; READING_SIZE]);
    CONNECTED.store(true, Ordering::Relaxed);
    assert_eq!(file.read(&mut bytes).await, Ok(24));
    assert_eq!(
        bytes,
        record(sensor::TEMPERATURE, -3, [-100, 0, 0], 1_000_000)
    );
    file.close(system).await.unwrap();
}

#[task::test]
async fn two_readers_share_one_opening_until_the_last_close() {
    static CONNECTED: AtomicBool = AtomicBool::new(true);
    static CHANNELS: &[(Quantity, [i32; 3])] = &[(Quantity::Pressure, [100_000_000, 0, 0])];
    let (task, system) = initialize().await;
    SensorHandle::new(SensorMock::new(CHANNELS, &CONNECTED))
        .mount(system, task, "test")
        .await
        .unwrap();
    let mut first = open(system, task, PATH).await.unwrap();
    let mut second = first.duplicate().await.unwrap();
    first
        .control(SELECT_QUANTITY, &request(sensor::PRESSURE))
        .await
        .unwrap();
    let mut bytes = [0; READING_SIZE];
    assert_eq!(first.read(&mut bytes).await, Ok(24));
    first.close(system).await.unwrap();
    assert_eq!(
        open(system, task, PATH).await.err(),
        Some(Kind::ResourceBusy)
    );
    assert_eq!(second.read(&mut bytes).await, Ok(24));
    assert_eq!(
        bytes,
        record(sensor::PRESSURE, -3, [100_000_000, 0, 0], 2_000_000)
    );
    second.close(system).await.unwrap();
    let mut next = open(system, task, PATH).await.unwrap();
    assert_eq!(next.read(&mut bytes).await, Err(Kind::InvalidState));
    next.close(system).await.unwrap();
}

#[task::test]
#[allow(
    clippy::disallowed_types,
    reason = "Wake requires the standard Arc on Linux"
)]
async fn a_poll_waits_for_a_conversion() {
    use std::{
        sync::{Arc, OnceLock},
        task::{Wake, Waker},
    };
    static RUNNING: AtomicBool = AtomicBool::new(false);
    static COMPLETE: AtomicBool = AtomicBool::new(false);
    static NOTIFY: OnceLock<fn()> = OnceLock::new();
    /// A sensor that needs a conversion for each sample.
    struct Slow;
    impl Sensor for Slow {
        fn limits(&self, _: Quantity) -> Option<SamplingLimits> {
            Some(SamplingLimits {
                minimum_rate_millihertz: 0,
                maximum_rate_millihertz: 1000,
            })
        }
        fn sample(&mut self, _: Quantity) -> Result<Sample, Error> {
            // The first call starts the conversion. The test completes it.
            if COMPLETE.swap(false, Ordering::Relaxed) {
                return Ok(Sample {
                    values: [1, 0, 0],
                    timestamp_microseconds: 2,
                });
            }
            RUNNING.store(true, Ordering::Relaxed);
            Err(Error::Busy)
        }
        fn sample_ready(&self, quantity: Quantity) -> bool {
            // Only the temperature needs a conversion.
            quantity != Quantity::Temperature || !RUNNING.load(Ordering::Relaxed)
        }
        fn set_readiness_callback(&mut self, notify: fn()) {
            NOTIFY.set(notify).unwrap();
        }
    }
    struct Signal(AtomicBool);
    impl Wake for Signal {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Release);
        }
    }

    let (task, system) = initialize().await;
    SensorHandle::new(Slow)
        .mount(system, task, "test")
        .await
        .unwrap();
    let mut file = open(system, task, PATH).await.unwrap();
    let probe = file.as_synchronous_file_mut().readiness();
    // Without a selection a read fails at once, so a poll does not wait.
    assert_eq!(
        probe.events(ReadyEvents::READ),
        Ok((ReadyEvents::READ, true))
    );
    file.control(SELECT_QUANTITY, &request(sensor::TEMPERATURE))
        .await
        .unwrap();
    // No conversion runs, so a read can start one.
    assert_eq!(
        probe.events(ReadyEvents::READ),
        Ok((ReadyEvents::READ, true))
    );
    let mut bytes = [0; READING_SIZE];
    assert_eq!(file.read(&mut bytes).await, Err(Kind::WouldBlock));
    let waiter = core::pin::pin!(ReadinessWaiter::default());
    let signal = Arc::new(Signal(AtomicBool::new(false)));
    waiter
        .as_ref()
        .register(&Waker::from(signal.clone()))
        .unwrap();
    assert_eq!(
        probe.events(ReadyEvents::READ),
        Ok((ReadyEvents::empty(), true))
    );
    // A new selection can be ready, so it wakes the waiter.
    file.control(SELECT_QUANTITY, &request(sensor::PRESSURE))
        .await
        .unwrap();
    assert!(signal.0.swap(false, Ordering::AcqRel));
    assert_eq!(
        probe.events(ReadyEvents::READ),
        Ok((ReadyEvents::READ, true))
    );
    file.control(SELECT_QUANTITY, &request(sensor::TEMPERATURE))
        .await
        .unwrap();
    waiter
        .as_ref()
        .register(&Waker::from(signal.clone()))
        .unwrap();
    assert_eq!(
        probe.events(ReadyEvents::READ),
        Ok((ReadyEvents::empty(), true))
    );
    COMPLETE.store(true, Ordering::Relaxed);
    RUNNING.store(false, Ordering::Relaxed);
    NOTIFY.get().unwrap()();
    assert!(signal.0.load(Ordering::Acquire));
    assert_eq!(
        probe.events(ReadyEvents::READ),
        Ok((ReadyEvents::READ, true))
    );
    assert_eq!(file.read(&mut bytes).await, Ok(24));
    file.close(system).await.unwrap();
}

#[task::test]
async fn the_last_close_stops_a_sensor_and_discards_its_result() {
    static STOPS: AtomicU32 = AtomicU32::new(0);
    static REACHABLE: AtomicBool = AtomicBool::new(true);
    /// A sensor in a continuous mode. A result holds the number of the stops
    /// before its conversion.
    struct Continuous {
        result: Option<u32>,
    }
    impl Sensor for Continuous {
        const HAS_STOP: bool = true;

        fn limits(&self, _: Quantity) -> Option<SamplingLimits> {
            Some(SamplingLimits {
                minimum_rate_millihertz: 1,
                maximum_rate_millihertz: 1000,
            })
        }
        fn sample(&mut self, _: Quantity) -> Result<Sample, Error> {
            let Some(stops) = self.result.take() else {
                if !REACHABLE.load(Ordering::Relaxed) {
                    return Err(Error::Disconnected);
                }
                self.result = Some(STOPS.load(Ordering::Relaxed));
                return Err(Error::Busy);
            };
            Ok(Sample {
                values: [stops.cast_signed(), 0, 0],
                timestamp_microseconds: 0,
            })
        }
        fn sample_ready(&self, _: Quantity) -> bool {
            true
        }
        fn set_readiness_callback(&mut self, _: fn()) {}
        fn stop(&mut self) {
            self.result = None;
            STOPS.fetch_add(1, Ordering::Relaxed);
        }
    }

    let (task, system) = initialize().await;
    SensorHandle::new(Continuous { result: None })
        .mount(system, task, "test")
        .await
        .unwrap();
    let selection = request(sensor::TEMPERATURE);
    let mut bytes = [0; READING_SIZE];

    // A duplicate keeps the sensor running. The result is not read.
    let mut first = open(system, task, PATH).await.unwrap();
    let second = first.duplicate().await.unwrap();
    first.control(SELECT_QUANTITY, &selection).await.unwrap();
    assert_eq!(first.read(&mut bytes).await, Err(Kind::WouldBlock));
    first.close(system).await.unwrap();
    assert_eq!(STOPS.load(Ordering::Relaxed), 0);
    second.close(system).await.unwrap();
    assert_eq!(STOPS.load(Ordering::Relaxed), 1);

    // The next opening does not receive the old result. A drop without a close,
    // as at the end of a program, also stops the sensor.
    let mut next = open(system, task, PATH).await.unwrap();
    next.control(SELECT_QUANTITY, &selection).await.unwrap();
    assert_eq!(next.read(&mut bytes).await, Err(Kind::WouldBlock));
    assert_eq!(next.read(&mut bytes).await, Ok(24));
    assert_eq!(bytes[4..8], 1_i32.to_le_bytes());
    drop(next);
    assert_eq!(STOPS.load(Ordering::Relaxed), 2);

    // A sensor that does not answer does not block the close or the next
    // opening. The read reports the error.
    REACHABLE.store(false, Ordering::Relaxed);
    let mut last = open(system, task, PATH).await.unwrap();
    last.control(SELECT_QUANTITY, &selection).await.unwrap();
    assert_eq!(last.read(&mut bytes).await, Err(Kind::DeviceUnavailable));
    last.close(system).await.unwrap();
    open(system, task, PATH)
        .await
        .unwrap()
        .close(system)
        .await
        .unwrap();
}

/// `xila_poll_wait` yields after a result without a precise readiness. A
/// program that repeats `poll` and `read` then does not stop other tasks.
#[task::test]
async fn a_poll_of_a_sensor_without_readiness_is_not_precise() {
    struct Starting;
    impl Sensor for Starting {
        const HAS_READINESS: bool = false;
        fn limits(&self, _: Quantity) -> Option<SamplingLimits> {
            Some(SamplingLimits {
                minimum_rate_millihertz: 0,
                maximum_rate_millihertz: 1000,
            })
        }
        fn sample(&mut self, _: Quantity) -> Result<Sample, Error> {
            Err(Error::Busy)
        }
        fn sample_ready(&self, _: Quantity) -> bool {
            unreachable!("the node has no readiness")
        }
        fn set_readiness_callback(&mut self, _: fn()) {}
    }

    let (task, system) = initialize().await;
    SensorHandle::new(Starting)
        .mount(system, task, "test")
        .await
        .unwrap();
    let mut file = open(system, task, PATH).await.unwrap();
    file.control(SELECT_QUANTITY, &request(sensor::TEMPERATURE))
        .await
        .unwrap();
    let probe = file.as_synchronous_file_mut().readiness();
    let mut bytes = [0; READING_SIZE];
    for _ in 0..2 {
        assert_eq!(file.read(&mut bytes).await, Err(Kind::WouldBlock));
        assert_eq!(
            probe.events(ReadyEvents::READ),
            Ok((ReadyEvents::READ, false))
        );
    }
    file.close(system).await.unwrap();
}
