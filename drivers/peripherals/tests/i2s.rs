#![cfg(all(target_os = "linux", feature = "i2s", feature = "vfs"))]
#![allow(
    clippy::disallowed_types,
    reason = "Wake uses the standard Arc on Linux"
)]

//! I2S device nodes: a simulated controller is mounted at `/devices/i2s/<name>`
//! and driven through the VFS `File` API and control commands.

mod support;

use std::{
    pin::pin,
    sync::Arc,
    task::{Wake, Waker},
};

use device::i2s::{
    ABI_VERSION, ConfigurationAbi, DIRECTION_RECEIVE, DIRECTION_TRANSMIT, GET_CAPABILITIES,
    GET_CONFIGURATION, GET_STATUS, ROLE_TARGET, SET_CONFIGURATION, STANDARD_PCM_SHORT, START, STOP,
    StatusAbi, VersionAbi,
};
use drivers_peripherals::{DeviceClass, i2s::I2sHandle};
use file_system::{ReadyEvents, readiness::ReadinessWaiter};
use io_error::Kind;
use peripherals::i2s::{I2sMock, I2sMockLine};
use portable_atomic::{AtomicBool, Ordering};
use support::{initialize, open};

const VERSION: VersionAbi = VersionAbi {
    version: ABI_VERSION,
    reserved: 0,
};

/// 24-bit stereo, both directions: 6-byte frames.
const CONFIGURATION: ConfigurationAbi = ConfigurationAbi {
    version: ABI_VERSION,
    standard: STANDARD_PCM_SHORT,
    role: ROLE_TARGET,
    sample_rate: 44_100,
    sample_bits: 24,
    slot_bits: 0,
    channels: 2,
    directions: DIRECTION_TRANSMIT | DIRECTION_RECEIVE,
};

#[derive(Default)]
struct WakeFlag(AtomicBool);

impl Wake for WakeFlag {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::Release);
    }
}

fn line() -> &'static I2sMockLine<16> {
    Box::leak(Box::new(I2sMockLine::new()))
}

#[task::test]
async fn configuration_round_trips_and_needs_a_stopped_stream() {
    let (task, vfs) = initialize().await;
    let line = line();
    I2sHandle::new(I2sMock::new(line))
        .mount(vfs, task, "codec")
        .await
        .unwrap();
    let mut file = open(vfs, task, "/devices/i2s/codec").await.unwrap();

    let capabilities = file.control(GET_CAPABILITIES, &VERSION).await.unwrap();
    assert_eq!(capabilities.transmit_buffer_bytes, 16);
    assert_eq!(capabilities.maximum_channels, 16);

    assert_eq!(
        file.control(SET_CONFIGURATION, &CONFIGURATION).await,
        Ok(VERSION)
    );
    assert_eq!(
        file.control(GET_CONFIGURATION, &VERSION).await,
        Ok(ConfigurationAbi {
            slot_bits: 24,
            ..CONFIGURATION
        })
    );

    for invalid in [
        ConfigurationAbi {
            version: 2,
            ..CONFIGURATION
        },
        ConfigurationAbi {
            standard: 4,
            ..CONFIGURATION
        },
        ConfigurationAbi {
            sample_bits: 20,
            ..CONFIGURATION
        },
        ConfigurationAbi {
            directions: 0,
            ..CONFIGURATION
        },
    ] {
        assert_eq!(
            file.control(SET_CONFIGURATION, &invalid).await,
            Err(Kind::InvalidArgument)
        );
    }
    assert_eq!(
        file.control(
            SET_CONFIGURATION,
            &ConfigurationAbi {
                sample_rate: 384_000,
                ..CONFIGURATION
            }
        )
        .await,
        Err(Kind::Unsupported)
    );

    file.control(START, &VERSION).await.unwrap();
    assert_eq!(
        file.control(SET_CONFIGURATION, &CONFIGURATION).await,
        Err(Kind::ResourceBusy)
    );
    assert_eq!(file.control(START, &VERSION).await, Err(Kind::ResourceBusy));
    file.control(STOP, &VERSION).await.unwrap();
    file.control(STOP, &VERSION).await.unwrap();

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn transfers_whole_frames_and_reports_underruns_and_overruns() {
    let (task, vfs) = initialize().await;
    let line = line();
    I2sHandle::new(I2sMock::new(line))
        .mount(vfs, task, "codec")
        .await
        .unwrap();
    let mut file = open(vfs, task, "/devices/i2s/codec").await.unwrap();
    file.control(SET_CONFIGURATION, &CONFIGURATION)
        .await
        .unwrap();

    // Transfers need a started direction.
    assert_eq!(file.write(&[0; 6]).await, Err(Kind::InvalidState));
    file.control(START, &VERSION).await.unwrap();

    // A write keeps whole frames only: 16 bytes of space hold two frames.
    let samples: Vec<u8> = (1..=20).collect();
    assert_eq!(file.write(&samples[..5]).await, Err(Kind::InvalidArgument));
    assert_eq!(file.write(&samples).await, Ok(12));
    assert_eq!(file.write(&samples[..6]).await, Err(Kind::WouldBlock));

    let mut sent = [0; 16];
    assert_eq!(line.transmitted(&mut sent), 12);
    assert_eq!(&sent[..12], &samples[..12]);

    // The next write wraps around the end of the buffer.
    assert_eq!(file.write(&samples[..12]).await, Ok(12));
    assert_eq!(line.transmitted(&mut sent[..12]), 12);
    assert_eq!(&sent[..12], &samples[..12]);

    assert_eq!(line.receive(&samples), 16);
    let mut received = [0; 20];
    assert_eq!(file.read(&mut received).await, Ok(12));
    assert_eq!(&received[..12], &samples[..12]);
    assert_eq!(file.read(&mut received).await, Err(Kind::WouldBlock));

    assert_eq!(
        file.control(GET_STATUS, &VERSION).await,
        Ok(StatusAbi {
            version: ABI_VERSION,
            running: DIRECTION_TRANSMIT | DIRECTION_RECEIVE,
            reserved: 0,
            underruns: 1,
            overruns: 1,
            writable: 16,
            readable: 4,
        })
    );

    // Closing stops the stream at once: the line takes no more samples.
    file.close(vfs).await.unwrap();
    assert_eq!(line.receive(&samples), 0);

    // A new opening starts with a stopped stream.
    let mut file = open(vfs, task, "/devices/i2s/codec").await.unwrap();
    let status = file.control(GET_STATUS, &VERSION).await.unwrap();
    assert_eq!(status.running, 0);
    assert_eq!(file.read(&mut received).await, Err(Kind::InvalidState));
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn readiness_follows_buffer_space_and_samples() {
    let (task, vfs) = initialize().await;
    let line = line();
    I2sHandle::new(I2sMock::new(line))
        .mount(vfs, task, "codec")
        .await
        .unwrap();
    let mut file = open(vfs, task, "/devices/i2s/codec").await.unwrap();
    file.control(SET_CONFIGURATION, &CONFIGURATION)
        .await
        .unwrap();
    file.control(START, &VERSION).await.unwrap();
    assert_eq!(file.write(&[0; 12]).await, Ok(12));

    let readiness = file.as_synchronous_file_mut().readiness();
    let interests = ReadyEvents::READ | ReadyEvents::WRITE;
    assert_eq!(
        readiness.events(interests),
        Ok((ReadyEvents::empty(), true))
    );

    let wake_flag = Arc::new(WakeFlag::default());
    let waker = Waker::from(wake_flag.clone());
    let waiter = pin!(ReadinessWaiter::default());
    waiter.as_ref().register(&waker).unwrap();

    // The hardware frees space and receives a frame.
    assert_eq!(line.transmitted(&mut [0; 6]), 6);
    assert!(wake_flag.0.load(Ordering::Acquire));
    assert_eq!(line.receive(&[0; 6]), 6);
    assert_eq!(readiness.events(interests), Ok((interests, true)));

    // Stopped directions are ready, so a waiting caller sees `InvalidState`.
    file.control(STOP, &VERSION).await.unwrap();
    assert_eq!(readiness.events(interests), Ok((interests, true)));
    file.close(vfs).await.unwrap();
}
