#![cfg(all(target_os = "linux", feature = "pwm"))]

//! PWM device nodes: a `PwmMock` controller is mounted as `/devices/pwm/pwm0`
//! and driven through the VFS `File` API, plain writes and control commands.

extern crate alloc;

mod support;

use device::pwm::{
    GET_INFO, PwmDutyPermilleAbi, PwmFrequencyAbi, PwmInfoAbi, PwmVersionAbi, SET_DUTY_PERMILLE,
    SET_FREQUENCY,
};
use drivers_peripherals::pwm::mount_pwm;
use io_error::Kind;
use peripherals::pwm::{ChannelId, PwmController, PwmMock};
use support::{initialize, open};

const MIN_FREQUENCY_HZ: u32 = 1_000;
const MAX_FREQUENCY_HZ: u32 = 100_000;
const MAX_DUTY: u16 = 1_200;

fn leaked_mock() -> &'static PwmMock<2> {
    Box::leak(Box::new(PwmMock::new(
        MIN_FREQUENCY_HZ,
        MAX_FREQUENCY_HZ,
        MAX_DUTY,
    )))
}

fn version() -> PwmVersionAbi {
    PwmVersionAbi {
        version: 1,
        reserved: 0,
    }
}

#[task::test]
async fn plain_write_and_read_round_trip_the_duty() {
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    mount_pwm(vfs, task, "pwm0", mock, ChannelId::new(0))
        .await
        .unwrap();

    let mut file = open(vfs, task, "/devices/pwm/pwm0").await.unwrap();

    assert_eq!(file.write(&600u16.to_le_bytes()).await.unwrap(), 2);
    assert_eq!(mock.duty_cycle(ChannelId::new(0)), Ok(600));

    let mut buffer = [0u8; 2];
    assert_eq!(file.read(&mut buffer).await.unwrap(), 2);
    assert_eq!(u16::from_le_bytes(buffer), 600);

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn out_of_range_and_partial_writes_are_rejected() {
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    mount_pwm(vfs, task, "range0", mock, ChannelId::new(0))
        .await
        .unwrap();

    let mut file = open(vfs, task, "/devices/pwm/range0").await.unwrap();

    assert_eq!(
        file.write(&(MAX_DUTY + 1).to_le_bytes()).await.err(),
        Some(Kind::InvalidArgument)
    );
    assert_eq!(file.write(&[0x01]).await.err(), Some(Kind::InvalidArgument));
    assert_eq!(
        file.write(&[0x01, 0x00, 0x00]).await.err(),
        Some(Kind::InvalidArgument)
    );
    // Nothing was applied by the rejected writes.
    assert_eq!(mock.duty_cycle(ChannelId::new(0)), Ok(0));

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn permille_maps_to_the_channel_max_duty() {
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    mount_pwm(vfs, task, "permille0", mock, ChannelId::new(0))
        .await
        .unwrap();

    let mut file = open(vfs, task, "/devices/pwm/permille0").await.unwrap();

    let info: PwmInfoAbi = file
        .control(
            SET_DUTY_PERMILLE,
            &PwmDutyPermilleAbi {
                version: 1,
                permille: 500,
            },
        )
        .await
        .unwrap();
    assert_eq!(info.max_duty_cycle, MAX_DUTY);
    assert_eq!(mock.duty_cycle(ChannelId::new(0)), Ok(MAX_DUTY / 2));

    assert_eq!(
        file.control(
            SET_DUTY_PERMILLE,
            &PwmDutyPermilleAbi {
                version: 1,
                permille: 1_001,
            },
        )
        .await
        .err(),
        Some(Kind::InvalidArgument)
    );

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn frequency_is_set_and_reported_by_get_info() {
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    mount_pwm(vfs, task, "freq0", mock, ChannelId::new(1))
        .await
        .unwrap();

    let mut file = open(vfs, task, "/devices/pwm/freq0").await.unwrap();

    let initial = file.control(GET_INFO, &version()).await.unwrap();
    assert_eq!(initial.channel_count, 2);
    assert_eq!(initial.max_duty_cycle, MAX_DUTY);
    assert_eq!(initial.frequency_hz, MIN_FREQUENCY_HZ);

    let info = file
        .control(
            SET_FREQUENCY,
            &PwmFrequencyAbi {
                version: 1,
                reserved: 0,
                frequency_hz: 20_000,
            },
        )
        .await
        .unwrap();
    assert_eq!(info.frequency_hz, 20_000);
    assert_eq!(mock.frequency_hz(ChannelId::new(1)), Ok(20_000));
    assert_eq!(
        file.control(GET_INFO, &version())
            .await
            .unwrap()
            .frequency_hz,
        20_000
    );

    assert_eq!(
        file.control(
            SET_FREQUENCY,
            &PwmFrequencyAbi {
                version: 1,
                reserved: 0,
                frequency_hz: MAX_FREQUENCY_HZ + 1,
            },
        )
        .await
        .err(),
        Some(Kind::InvalidArgument)
    );

    // Unknown ABI versions and non-zero reserved fields are refused.
    assert_eq!(
        file.control(
            GET_INFO,
            &PwmVersionAbi {
                version: 2,
                reserved: 0
            }
        )
        .await
        .err(),
        Some(Kind::InvalidArgument)
    );
    assert_eq!(
        file.control(
            GET_INFO,
            &PwmVersionAbi {
                version: 1,
                reserved: 7
            }
        )
        .await
        .err(),
        Some(Kind::InvalidArgument)
    );

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn second_open_of_the_node_is_busy() {
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    mount_pwm(vfs, task, "busy0", mock, ChannelId::new(0))
        .await
        .unwrap();

    let file = open(vfs, task, "/devices/pwm/busy0").await.unwrap();
    assert_eq!(
        open(vfs, task, "/devices/pwm/busy0").await.err(),
        Some(Kind::ResourceBusy)
    );

    file.close(vfs).await.unwrap();
    open(vfs, task, "/devices/pwm/busy0").await.unwrap();
}

#[task::test]
async fn channel_held_by_another_user_fails_the_mount() {
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    let _held = mock.open(ChannelId::new(0)).unwrap();

    assert!(
        mount_pwm(vfs, task, "held0", mock, ChannelId::new(0))
            .await
            .is_err()
    );
}
