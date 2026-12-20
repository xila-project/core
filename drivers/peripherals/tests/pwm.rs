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

#[task::test]
async fn channel_controls_and_atomic_update_are_independent() {
    use device::pwm::{
        self, APPLY, GET_CAPABILITIES, PwmSwitchAbi, PwmUpdateAbi, SET_ENABLED, SET_INVERTED,
    };
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    let channel = ChannelId::new(1);
    mount_pwm(vfs, task, "control", mock, channel)
        .await
        .unwrap();
    let mut file = open(vfs, task, "/devices/pwm/control").await.unwrap();
    let capabilities = file.control(GET_CAPABILITIES, &version()).await.unwrap();
    assert_eq!(
        capabilities.flags,
        pwm::ENABLE | pwm::POLARITY | pwm::ATOMIC_UPDATE
    );
    let switch = |value| PwmSwitchAbi {
        version: 1,
        value,
        reserved: 0,
    };
    assert_eq!(
        file.control(SET_ENABLED, &switch(2)).await.err(),
        Some(Kind::InvalidArgument)
    );
    file.control(SET_ENABLED, &switch(0)).await.unwrap();
    file.control(SET_INVERTED, &switch(1)).await.unwrap();
    assert_eq!(mock.enabled(channel), Ok(false));
    assert_eq!(mock.inverted(channel), Ok(true));
    assert_eq!(mock.enabled(ChannelId::new(0)), Ok(true));
    assert_eq!(mock.inverted(ChannelId::new(0)), Ok(false));
    let update = PwmUpdateAbi {
        version: 1,
        duty: 500,
        frequency_hz: 2000,
    };
    let info = file.control(APPLY, &update).await.unwrap();
    assert_eq!((info.frequency_hz, info.max_duty_cycle), (2000, MAX_DUTY));
    for invalid in [
        PwmUpdateAbi {
            frequency_hz: 1,
            duty: 1,
            ..update
        },
        PwmUpdateAbi {
            duty: MAX_DUTY + 1,
            frequency_hz: 3000,
            ..update
        },
    ] {
        assert_eq!(
            file.control(APPLY, &invalid).await.err(),
            Some(Kind::InvalidArgument)
        );
    }
    assert_eq!(mock.duty_cycle(channel), Ok(500));
    assert_eq!(mock.frequency_hz(channel), Ok(2000));
    let mut bytes = [0; 2];
    file.read(&mut bytes).await.unwrap();
    assert_eq!(u16::from_le_bytes(bytes), 500);
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn close_leaves_a_disabled_output_disabled() {
    use device::pwm::{PwmSwitchAbi, SET_ENABLED, SET_INVERTED};
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    let channel = ChannelId::new(0);
    mount_pwm(vfs, task, "disabled0", mock, channel)
        .await
        .unwrap();
    let on = PwmSwitchAbi {
        version: 1,
        value: 1,
        reserved: 0,
    };
    let off = PwmSwitchAbi { value: 0, ..on };

    let mut file = open(vfs, task, "/devices/pwm/disabled0").await.unwrap();
    file.write(&300u16.to_le_bytes()).await.unwrap();
    file.control(SET_INVERTED, &on).await.unwrap();
    file.control(SET_ENABLED, &off).await.unwrap();
    file.close(vfs).await.unwrap();

    // Nothing changes: the inactive level follows the polarity.
    let file = open(vfs, task, "/devices/pwm/disabled0").await.unwrap();
    assert_eq!(mock.enabled(channel), Ok(false));
    assert_eq!(mock.inverted(channel), Ok(true));
    assert_eq!(mock.duty_cycle(channel), Ok(300));
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn close_restores_the_polarity_and_keeps_the_output_levels() {
    use device::pwm::{PwmSwitchAbi, SET_INVERTED};
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    let channel = ChannelId::new(0);
    mount_pwm(vfs, task, "inverted0", mock, channel)
        .await
        .unwrap();
    let on = PwmSwitchAbi {
        version: 1,
        value: 1,
        reserved: 0,
    };

    let mut file = open(vfs, task, "/devices/pwm/inverted0").await.unwrap();
    file.write(&300u16.to_le_bytes()).await.unwrap();
    file.control(SET_INVERTED, &on).await.unwrap();
    file.close(vfs).await.unwrap();

    assert_eq!(mock.inverted(channel), Ok(false));
    assert_eq!(mock.duty_cycle(channel), Ok(MAX_DUTY - 300));
    let mut file = open(vfs, task, "/devices/pwm/inverted0").await.unwrap();
    let mut bytes = [0; 2];
    file.read(&mut bytes).await.unwrap();
    assert_eq!(u16::from_le_bytes(bytes), MAX_DUTY - 300);
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn a_failed_restore_fails_the_next_open_until_it_succeeds() {
    use device::pwm::{PwmSwitchAbi, SET_INVERTED};
    let (task, vfs) = initialize().await;
    let mock = leaked_mock();
    let channel = ChannelId::new(0);
    mount_pwm(vfs, task, "failed0", mock, channel)
        .await
        .unwrap();
    let on = PwmSwitchAbi {
        version: 1,
        value: 1,
        reserved: 0,
    };

    let mut file = open(vfs, task, "/devices/pwm/failed0").await.unwrap();
    file.write(&300u16.to_le_bytes()).await.unwrap();
    file.control(SET_INVERTED, &on).await.unwrap();
    mock.fail_switches(true);
    file.close(vfs).await.unwrap();

    assert_eq!(
        open(vfs, task, "/devices/pwm/failed0").await.err(),
        Some(Kind::InputOutput)
    );
    // The output stays as the program left it.
    assert_eq!(mock.inverted(channel), Ok(true));
    assert_eq!(mock.duty_cycle(channel), Ok(300));

    mock.fail_switches(false);
    let file = open(vfs, task, "/devices/pwm/failed0").await.unwrap();
    assert_eq!(mock.inverted(channel), Ok(false));
    assert_eq!(mock.duty_cycle(channel), Ok(MAX_DUTY - 300));
    file.close(vfs).await.unwrap();
}
