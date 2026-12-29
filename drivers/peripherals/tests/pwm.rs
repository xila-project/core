#![cfg(all(target_os = "linux", feature = "pwm"))]

//! PWM device nodes: a `PwmMock` controller is mounted as `/devices/pwm/pwm0`
//! and driven through the VFS `File` API, plain writes and control commands.

extern crate alloc;

mod support;

use device::pwm::{
    GET_INFO, PwmDutyPermilleAbi, PwmFrequencyAbi, PwmInfoAbi, PwmVersionAbi, SET_DUTY_PERMILLE,
    SET_FREQUENCY,
};
use drivers_peripherals::{DeviceClass, pwm::PwmHandle};
use embedded_hal::pwm::{ErrorType, SetDutyCycle};
use io_error::Kind;
use peripherals::pwm::{
    Capabilities, ChannelCapabilities, ChannelId, Error, MockPwmChannel, PwmController, PwmMock,
};
use portable_atomic::{AtomicUsize, Ordering};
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
    PwmHandle::new(mock, ChannelId::new(0))
        .unwrap()
        .mount(vfs, task, "pwm0")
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
    PwmHandle::new(mock, ChannelId::new(0))
        .unwrap()
        .mount(vfs, task, "range0")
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
    PwmHandle::new(mock, ChannelId::new(0))
        .unwrap()
        .mount(vfs, task, "permille0")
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
    PwmHandle::new(mock, ChannelId::new(1))
        .unwrap()
        .mount(vfs, task, "freq0")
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
    PwmHandle::new(mock, ChannelId::new(0))
        .unwrap()
        .mount(vfs, task, "busy0")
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

#[test]
fn a_channel_held_by_another_user_has_no_handle() {
    let mock = leaked_mock();
    let _held = mock.open(ChannelId::new(0)).unwrap();
    assert_eq!(
        PwmHandle::new(mock, ChannelId::new(0)).err(),
        Some(Kind::ResourceBusy)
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
    PwmHandle::new(mock, channel)
        .unwrap()
        .mount(vfs, task, "control")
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

/// Counts every call that writes to the output of a [`PwmMock`].
struct CountingPwm {
    mock: PwmMock<1>,
    writes: AtomicUsize,
}

impl CountingPwm {
    fn count(&self) -> &PwmMock<1> {
        self.writes.fetch_add(1, Ordering::Relaxed);
        &self.mock
    }
}

struct CountingChannel<'a> {
    channel: MockPwmChannel<'a, 1>,
    writes: &'a AtomicUsize,
}

impl ErrorType for CountingChannel<'_> {
    type Error = Error;
}

impl SetDutyCycle for CountingChannel<'_> {
    fn max_duty_cycle(&self) -> u16 {
        self.channel.max_duty_cycle()
    }

    fn set_duty_cycle(&mut self, duty: u16) -> Result<(), Error> {
        self.writes.fetch_add(1, Ordering::Relaxed);
        self.channel.set_duty_cycle(duty)
    }
}

impl PwmController for CountingPwm {
    type Channel<'a> = CountingChannel<'a>;

    fn capabilities(&self) -> Capabilities {
        self.mock.capabilities()
    }

    fn channel_capabilities(&self, channel: ChannelId) -> ChannelCapabilities {
        self.mock.channel_capabilities(channel)
    }

    fn open(&self, channel: ChannelId) -> Result<Self::Channel<'_>, Error> {
        Ok(CountingChannel {
            channel: self.mock.open(channel)?,
            writes: &self.writes,
        })
    }

    fn set_enabled(&self, channel: ChannelId, enabled: bool) -> Result<(), Error> {
        self.count().set_enabled(channel, enabled)
    }

    fn set_inverted(&self, channel: ChannelId, inverted: bool) -> Result<(), Error> {
        self.count().set_inverted(channel, inverted)
    }

    fn apply(&self, channel: ChannelId, frequency_hz: u32, duty: u16) -> Result<(), Error> {
        self.count().apply(channel, frequency_hz, duty)
    }

    fn set_frequency(&self, channel: ChannelId, frequency_hz: u32) -> Result<(), Error> {
        self.count().set_frequency(channel, frequency_hz)
    }

    fn frequency_hz(&self, channel: ChannelId) -> Result<u32, Error> {
        self.mock.frequency_hz(channel)
    }
}

#[task::test]
async fn close_writes_nothing_to_the_output() {
    use device::pwm::{PwmSwitchAbi, SET_ENABLED, SET_INVERTED};
    let (task, vfs) = initialize().await;
    let controller: &'static CountingPwm = Box::leak(Box::new(CountingPwm {
        mock: PwmMock::new(MIN_FREQUENCY_HZ, MAX_FREQUENCY_HZ, MAX_DUTY),
        writes: AtomicUsize::new(0),
    }));
    let channel = ChannelId::new(0);
    PwmHandle::new(controller, channel)
        .unwrap()
        .mount(vfs, task, "kept0")
        .await
        .unwrap();
    let switch = |value| PwmSwitchAbi {
        version: 1,
        value,
        reserved: 0,
    };

    // A disabled, inverted output, then an enabled, inverted output.
    for (opening, enabled) in [false, true].into_iter().enumerate() {
        let mut file = open(vfs, task, "/devices/pwm/kept0").await.unwrap();
        file.write(&300u16.to_le_bytes()).await.unwrap();
        file.control(SET_INVERTED, &switch(1)).await.unwrap();
        file.control(SET_ENABLED, &switch(enabled.into()))
            .await
            .unwrap();
        file.close(vfs).await.unwrap();

        // The next opening runs any work that the close deferred.
        let file = open(vfs, task, "/devices/pwm/kept0").await.unwrap();
        file.close(vfs).await.unwrap();

        // Only the three writes of each program reach the controller.
        assert_eq!(controller.writes.load(Ordering::Relaxed), 3 * (opening + 1));
        assert_eq!(controller.mock.enabled(channel), Ok(enabled));
        assert_eq!(controller.mock.inverted(channel), Ok(true));
        assert_eq!(controller.mock.duty_cycle(channel), Ok(300));
    }
}
