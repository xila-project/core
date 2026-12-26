//! Addressable LED strip device nodes under `/devices/led/<name>`.
//!
//! Writes take packed logical bytes (`[R, G, B]` or `[R, G, B, W]`) for the
//! complete strip. Wrong lengths fail with `InvalidArgument` and change
//! nothing. The driver owns the single wire frame buffer; the node encodes
//! directly into it with integer brightness scaling and starts transmission
//! without waiting. A transfer in progress returns `WouldBlock`; `poll` reports
//! `WRITE` when idle. Reads return `Unsupported`. LEDs keep their last frame
//! after close. Opening is exclusive (`ResourceBusy` for a second open) and
//! resets brightness to [`DEFAULT_BRIGHTNESS`].

use device::led_strip::{self, ABI_VERSION, DEFAULT_BRIGHTNESS, GET_INFO, InfoAbi, SET_BRIGHTNESS};
use file_system::{ControlCommand, ControlCommandIdentifier, ReadyEvents};
use io_error::{Kind, Result};
use peripherals::led_strip::{ChipType, ColorOrder, Configuration, Error, LedStrip, scale_channel};
use shared::AnyByLayout;

use crate::PeripheralHandle;

/// Adapts one addressable LED strip to [`PeripheralHandle`].
pub struct LedStripHandle<C> {
    controller: C,
    configuration: Configuration,
    byte_length: usize,
    brightness: u8,
}

impl<C: LedStrip> LedStripHandle<C> {
    /// Creates a handle for `controller` without allocating a frame buffer.
    pub fn new(mut controller: C) -> Result<Self> {
        let configuration = controller.configuration();
        let byte_length = configuration.byte_length().ok_or(Kind::InvalidArgument)?;
        controller.set_readiness_callback(|| {
            file_system::readiness::notify_readiness();
        });
        Ok(Self {
            controller,
            configuration,
            byte_length,
            brightness: DEFAULT_BRIGHTNESS,
        })
    }

    fn info(&self) -> InfoAbi {
        let chip_type = match self.configuration.chip_type {
            ChipType::Ws2812 => led_strip::CHIP_WS2812,
            ChipType::Sk6812Rgb => led_strip::CHIP_SK6812_RGB,
            ChipType::Sk6812Rgbw => led_strip::CHIP_SK6812_RGBW,
        };
        let color_order = match self.configuration.color_order {
            ColorOrder::Rgb => led_strip::COLOR_ORDER_RGB,
            ColorOrder::Grb => led_strip::COLOR_ORDER_GRB,
            ColorOrder::Bgr => led_strip::COLOR_ORDER_BGR,
            ColorOrder::Rgbw => led_strip::COLOR_ORDER_RGBW,
            ColorOrder::Grbw => led_strip::COLOR_ORDER_GRBW,
        };
        InfoAbi {
            version: ABI_VERSION,
            led_count: self.configuration.led_count,
            chip_type,
            color_order,
            brightness: self.brightness,
            bytes_per_led: self.configuration.color_order.channels(),
        }
    }
}

impl<C: LedStrip + Send> PeripheralHandle for LedStripHandle<C> {
    const HAS_READINESS: bool = true;

    fn start_session(&mut self) {
        self.brightness = DEFAULT_BRIGHTNESS;
    }

    fn readiness(&mut self, interests: ReadyEvents) -> ReadyEvents {
        let ready = if self.controller.ready() {
            ReadyEvents::WRITE
        } else {
            ReadyEvents::empty()
        };
        interests & ready
    }

    fn read(&mut self, _: &mut [u8]) -> Result<usize> {
        Err(Kind::Unsupported)
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        if buffer.len() != self.byte_length {
            return Err(Kind::InvalidArgument);
        }
        let destination = self.controller.frame().map_err(map_error)?;
        if destination.len() != self.byte_length {
            return Err(Kind::InputOutput);
        }
        encode_pixels(
            self.configuration.color_order,
            self.brightness,
            buffer,
            destination,
        );
        self.controller.start().map_err(map_error)?;
        Ok(buffer.len())
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        if command == GET_INFO::IDENTIFIER {
            let request = GET_INFO::cast_input(input)?;
            check_header(request.version, request.reserved)?;
            *GET_INFO::cast_output(output)? = self.info();
        } else if command == SET_BRIGHTNESS::IDENTIFIER {
            let request = SET_BRIGHTNESS::cast_input(input)?;
            check_header(request.version, u16::from(request.reserved))?;
            self.brightness = request.brightness;
            *SET_BRIGHTNESS::cast_output(output)? = self.info();
        } else {
            return Err(Kind::Unsupported);
        }
        Ok(())
    }
}

fn check_header(version: u16, reserved: u16) -> Result<()> {
    if version == ABI_VERSION && reserved == 0 {
        Ok(())
    } else {
        Err(Kind::InvalidArgument)
    }
}

fn encode_pixels(color_order: ColorOrder, brightness: u8, source: &[u8], destination: &mut [u8]) {
    let channels = usize::from(color_order.channels());
    let (first, second, third) = match color_order {
        ColorOrder::Rgb | ColorOrder::Rgbw => (0, 1, 2),
        ColorOrder::Grb | ColorOrder::Grbw => (1, 0, 2),
        ColorOrder::Bgr => (2, 1, 0),
    };
    for (src, dst) in source
        .chunks_exact(channels)
        .zip(destination.chunks_exact_mut(channels))
    {
        dst[0] = scale_channel(src[first], brightness);
        dst[1] = scale_channel(src[second], brightness);
        dst[2] = scale_channel(src[third], brightness);
        if let (Some(out), Some(&value)) = (dst.get_mut(3), src.get(3)) {
            *out = scale_channel(value, brightness);
        }
    }
}

fn map_error(error: Error) -> Kind {
    match error {
        Error::InvalidLength => Kind::InvalidArgument,
        Error::Busy => Kind::WouldBlock,
        Error::Unsupported => Kind::Unsupported,
        Error::Other => Kind::InputOutput,
    }
}

/// Mounts `controller` at `/devices/led/<name>`.
#[cfg(feature = "vfs")]
pub async fn mount_led_strip<C: LedStrip + Send + 'static>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    controller: C,
) -> Result<()> {
    use file_system::Path;
    let path = crate::mount::device_path(Path::LED_DEVICES, name)?;
    let handle = LedStripHandle::new(controller)?;
    crate::mount::prepare_device_directory(virtual_file_system, task, Path::LED_DEVICES).await?;
    crate::mount_peripheral(virtual_file_system, task, path, handle).await
}
