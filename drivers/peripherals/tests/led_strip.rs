#![cfg(all(target_os = "linux", feature = "led-strip", feature = "vfs"))]

mod support;

use device::led_strip::{
    ABI_VERSION, BrightnessAbi, CHIP_SK6812_RGBW, CHIP_WS2812, COLOR_ORDER_BGR, COLOR_ORDER_GRB,
    COLOR_ORDER_GRBW, DEFAULT_BRIGHTNESS, GET_INFO, InfoAbi, SET_BRIGHTNESS, VersionAbi,
};
use drivers_peripherals::{DeviceClass, led_strip::LedStripHandle};
use file_system::{ReadyEvents, readiness::ReadinessWaiter};
use io_error::Kind;
use peripherals::led_strip::{
    ChipType, ColorOrder, Configuration, Error, LedStripMock, LedStripMockState,
};
use portable_atomic::{AtomicBool, Ordering};
use support::{initialize, open};

const PATH: &str = "/devices/led/status";
const VER: VersionAbi = VersionAbi {
    version: ABI_VERSION,
    reserved: 0,
};
fn bright(brightness: u8) -> BrightnessAbi {
    BrightnessAbi {
        version: ABI_VERSION,
        brightness,
        reserved: 0,
    }
}
const fn strip_config(
    led_count: u16,
    color_order: ColorOrder,
    chip_type: ChipType,
) -> Configuration {
    Configuration {
        led_count,
        color_order,
        chip_type,
    }
}

#[task::test]
#[allow(clippy::disallowed_types, reason = "Wake requires std Arc on Linux")]
async fn led_strip_scaling_readiness_and_exclusive_open() {
    use std::{
        sync::Arc,
        task::{Wake, Waker},
    };
    struct Signal(AtomicBool);
    impl Wake for Signal {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Release);
        }
    }
    static GRB: LedStripMockState<6> = LedStripMockState::new();
    static RGBW: LedStripMockState<4> = LedStripMockState::new();
    static BGR: LedStripMockState<3> = LedStripMockState::new();
    let (task, system) = initialize().await;
    LedStripHandle::new(LedStripMock::new(
        strip_config(2, ColorOrder::Grb, ChipType::Ws2812),
        &GRB,
    ))
    .unwrap()
    .mount(system, task, "status")
    .await
    .unwrap();
    LedStripHandle::new(LedStripMock::new(
        strip_config(1, ColorOrder::Grbw, ChipType::Sk6812Rgbw),
        &RGBW,
    ))
    .unwrap()
    .mount(system, task, "rgbw")
    .await
    .unwrap();
    LedStripHandle::new(LedStripMock::new(
        strip_config(1, ColorOrder::Bgr, ChipType::Ws2812),
        &BGR,
    ))
    .unwrap()
    .mount(system, task, "bgr")
    .await
    .unwrap();
    let mut file = open(system, task, PATH).await.unwrap();
    let info = InfoAbi {
        version: 1,
        led_count: 2,
        chip_type: CHIP_WS2812,
        color_order: COLOR_ORDER_GRB,
        brightness: DEFAULT_BRIGHTNESS,
        bytes_per_led: 3,
    };
    assert_eq!(file.control(GET_INFO, &VER).await.unwrap(), info);
    let probe = file.as_synchronous_file_mut().readiness();
    assert_eq!(
        probe.events(ReadyEvents::WRITE),
        Ok((ReadyEvents::WRITE, true))
    );
    GRB.set_hold_busy(true);
    let frame = [255, 128, 0, 0, 255, 128];
    assert_eq!(file.write(&frame).await, Ok(6));
    assert_eq!(GRB.last_frame(), [8, 16, 0, 16, 0, 8]);
    assert_eq!(file.write(&frame).await, Err(Kind::WouldBlock));
    for bad in [&frame[..0], &frame[..5], &[0u8; 7]] {
        assert_eq!(file.write(bad).await, Err(Kind::InvalidArgument));
    }
    let waiter = core::pin::pin!(ReadinessWaiter::default());
    let signal = Arc::new(Signal(AtomicBool::new(false)));
    waiter
        .as_ref()
        .register(&Waker::from(signal.clone()))
        .unwrap();
    assert_eq!(
        probe.events(ReadyEvents::WRITE),
        Ok((ReadyEvents::empty(), true))
    );
    GRB.set_hold_busy(false);
    GRB.finish();
    assert!(signal.0.load(Ordering::Acquire));
    assert_eq!(
        probe.events(ReadyEvents::WRITE),
        Ok((ReadyEvents::WRITE, true))
    );
    assert_eq!(GRB.writes(), 1);
    let updated = file.control(SET_BRIGHTNESS, &bright(255)).await.unwrap();
    assert_eq!(file.write(&frame).await, Ok(6));
    assert_eq!(GRB.last_frame(), [128, 255, 0, 255, 0, 128]);
    assert_eq!(file.read(&mut [0u8; 6]).await, Err(Kind::Unsupported));
    assert_eq!(
        file.control(
            SET_BRIGHTNESS,
            &BrightnessAbi {
                version: 0,
                ..bright(1)
            }
        )
        .await,
        Err(Kind::InvalidArgument)
    );
    assert_eq!(
        file.control(
            SET_BRIGHTNESS,
            &BrightnessAbi {
                reserved: 1,
                ..bright(1)
            }
        )
        .await,
        Err(Kind::InvalidArgument)
    );
    assert_eq!(file.control(GET_INFO, &VER).await, Ok(updated));
    for (error, kind) in [
        (Error::InvalidLength, Kind::InvalidArgument),
        (Error::Busy, Kind::WouldBlock),
        (Error::Unsupported, Kind::Unsupported),
        (Error::Other, Kind::InputOutput),
    ] {
        GRB.set_next_error(Some(error));
        assert_eq!(file.write(&frame).await, Err(kind));
    }
    assert_eq!(
        open(system, task, PATH).await.err(),
        Some(Kind::ResourceBusy)
    );
    let duplicate = file.duplicate().await.unwrap();
    file.close(system).await.unwrap();
    assert_eq!(
        open(system, task, PATH).await.err(),
        Some(Kind::ResourceBusy)
    );
    duplicate.close(system).await.unwrap();
    let mut next = open(system, task, PATH).await.unwrap();
    assert_eq!(
        next.control(GET_INFO, &VER).await.unwrap().brightness,
        DEFAULT_BRIGHTNESS
    );
    next.close(system).await.unwrap();
    let mut rgbw = open(system, task, "/devices/led/rgbw").await.unwrap();
    rgbw.control(SET_BRIGHTNESS, &bright(255)).await.unwrap();
    assert_eq!(rgbw.write(&[10, 20, 30, 40]).await, Ok(4));
    assert_eq!(RGBW.last_frame(), [20, 10, 30, 40]);
    let info = rgbw.control(GET_INFO, &VER).await.unwrap();
    assert_eq!(
        (info.chip_type, info.color_order, info.bytes_per_led),
        (CHIP_SK6812_RGBW, COLOR_ORDER_GRBW, 4)
    );
    rgbw.close(system).await.unwrap();
    let mut bgr = open(system, task, "/devices/led/bgr").await.unwrap();
    bgr.control(SET_BRIGHTNESS, &bright(255)).await.unwrap();
    assert_eq!(bgr.write(&[1, 2, 3]).await, Ok(3));
    assert_eq!(BGR.last_frame(), [3, 2, 1]);
    assert_eq!(
        bgr.control(GET_INFO, &VER).await.unwrap().color_order,
        COLOR_ORDER_BGR
    );
    bgr.close(system).await.unwrap();
}
