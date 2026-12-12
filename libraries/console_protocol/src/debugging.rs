//! Requests and responses for the optional debugging service.

use crate::{
    Error, MAXIMUM_DATA,
    message::{Reader, Writer},
};

/// Maximum byte length of each selector field. All four fields fit in one frame.
pub const MAXIMUM_SELECTOR_FIELD: usize = 126;
/// Maximum byte length of one text input request.
pub const MAXIMUM_INPUT_TEXT: usize = MAXIMUM_DATA - 1;

/// Input events carry the state of a key or button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputState {
    Released,
    Pressed,
}

/// Fields that identify a visible control. An empty field is unspecified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selector<'a> {
    pub role: &'a str,
    pub name: &'a str,
    pub text: &'a str,
    pub button: &'a str,
}

impl Selector<'_> {
    fn validate(&self) -> Result<(), Error> {
        if self.role.is_empty()
            && self.name.is_empty()
            && self.text.is_empty()
            && self.button.is_empty()
        {
            return Err(Error::InvalidMessage);
        }
        Ok(())
    }
}

/// One debugging operation. Every request ends with a control `Done` or
/// `Failure` message. Responses can precede this completion message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request<'a> {
    Diagnostics,
    Capabilities,
    Resolution,
    Screenshot,
    UserInterfaceTree {
        maximum_elements: u16,
        maximum_depth: u8,
    },
    Click(Selector<'a>),
    PointerClick {
        x: u16,
        y: u16,
    },
    PointerMove {
        x: u16,
        y: u16,
    },
    PointerButton {
        state: InputState,
    },
    Key {
        key: &'a str,
        state: InputState,
    },
    PressKey {
        key: &'a str,
    },
    Text {
        text: &'a str,
    },
}

mod operation {
    pub const DIAGNOSTICS: u8 = 0x01;
    pub const CAPABILITIES: u8 = 0x02;
    pub const RESOLUTION: u8 = 0x03;
    pub const SCREENSHOT: u8 = 0x04;
    pub const USER_INTERFACE_TREE: u8 = 0x05;
    pub const CLICK: u8 = 0x06;
    pub const POINTER_CLICK: u8 = 0x07;
    pub const POINTER_MOVE: u8 = 0x08;
    pub const POINTER_BUTTON: u8 = 0x09;
    pub const KEY: u8 = 0x0A;
    pub const PRESS_KEY: u8 = 0x0B;
    pub const TEXT: u8 = 0x0C;
}

impl<'a> Request<'a> {
    pub(crate) fn encode(self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self {
            Self::Diagnostics => writer.bytes(&[operation::DIAGNOSTICS]),
            Self::Capabilities => writer.bytes(&[operation::CAPABILITIES]),
            Self::Resolution => writer.bytes(&[operation::RESOLUTION]),
            Self::Screenshot => writer.bytes(&[operation::SCREENSHOT]),
            Self::UserInterfaceTree {
                maximum_elements,
                maximum_depth,
            } => {
                writer.bytes(&[operation::USER_INTERFACE_TREE, maximum_depth])?;
                writer.bytes(&maximum_elements.to_le_bytes())
            }
            Self::Click(selector) => {
                selector.validate()?;
                writer.bytes(&[operation::CLICK])?;
                writer.field(selector.role.as_bytes(), MAXIMUM_SELECTOR_FIELD)?;
                writer.field(selector.name.as_bytes(), MAXIMUM_SELECTOR_FIELD)?;
                writer.field(selector.text.as_bytes(), MAXIMUM_SELECTOR_FIELD)?;
                writer.field(selector.button.as_bytes(), MAXIMUM_SELECTOR_FIELD)
            }
            Self::PointerClick { x, y } | Self::PointerMove { x, y } => {
                let operation = if matches!(self, Self::PointerClick { .. }) {
                    operation::POINTER_CLICK
                } else {
                    operation::POINTER_MOVE
                };
                writer.bytes(&[operation])?;
                writer.bytes(&x.to_le_bytes())?;
                writer.bytes(&y.to_le_bytes())
            }
            Self::PointerButton { state } => writer.bytes(&[
                operation::POINTER_BUTTON,
                u8::from(state == InputState::Pressed),
            ]),
            Self::Key { key, state } => {
                writer.bytes(&[operation::KEY, u8::from(state == InputState::Pressed)])?;
                writer.field(key.as_bytes(), MAXIMUM_SELECTOR_FIELD)
            }
            Self::PressKey { key } => {
                writer.bytes(&[operation::PRESS_KEY])?;
                writer.field(key.as_bytes(), MAXIMUM_SELECTOR_FIELD)
            }
            Self::Text { text } => {
                writer.bytes(&[operation::TEXT])?;
                writer.field(text.as_bytes(), MAXIMUM_INPUT_TEXT)
            }
        }
    }

    pub(crate) fn decode(reader: &mut Reader<'a>) -> Result<Self, Error> {
        let operation = reader.byte()?;
        Ok(match operation {
            operation::DIAGNOSTICS => Self::Diagnostics,
            operation::CAPABILITIES => Self::Capabilities,
            operation::RESOLUTION => Self::Resolution,
            operation::SCREENSHOT => Self::Screenshot,
            operation::USER_INTERFACE_TREE => Self::UserInterfaceTree {
                maximum_depth: reader.byte()?,
                maximum_elements: u16::from_le_bytes(reader.array()?),
            },
            operation::CLICK => {
                let selector = Selector {
                    role: reader.text(MAXIMUM_SELECTOR_FIELD)?,
                    name: reader.text(MAXIMUM_SELECTOR_FIELD)?,
                    text: reader.text(MAXIMUM_SELECTOR_FIELD)?,
                    button: reader.text(MAXIMUM_SELECTOR_FIELD)?,
                };
                selector.validate()?;
                Self::Click(selector)
            }
            operation::POINTER_CLICK | operation::POINTER_MOVE => {
                let x = u16::from_le_bytes(reader.array()?);
                let y = u16::from_le_bytes(reader.array()?);
                if operation == operation::POINTER_CLICK {
                    Self::PointerClick { x, y }
                } else {
                    Self::PointerMove { x, y }
                }
            }
            operation::POINTER_BUTTON => Self::PointerButton {
                state: read_state(reader)?,
            },
            operation::KEY => Self::Key {
                state: read_state(reader)?,
                key: reader.text(MAXIMUM_SELECTOR_FIELD)?,
            },
            operation::PRESS_KEY => Self::PressKey {
                key: reader.text(MAXIMUM_SELECTOR_FIELD)?,
            },
            operation::TEXT => Self::Text {
                text: reader.text(MAXIMUM_INPUT_TEXT)?,
            },
            _ => return Err(Error::InvalidMessage),
        })
    }
}

fn read_state(reader: &mut Reader<'_>) -> Result<InputState, Error> {
    Ok(if reader.boolean()? {
        InputState::Pressed
    } else {
        InputState::Released
    })
}

/// Pixel layout in a screenshot stream. Pixels have no row padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PixelFormat {
    /// Two bytes per pixel, little-endian RGB565.
    Rgb565 = 0,
    /// Four bytes per pixel, red, green, blue and alpha in byte order.
    Rgba8888 = 1,
}

/// Dimensions and layout of the following screenshot bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screenshot {
    pub width: u16,
    pub height: u16,
    pub format: PixelFormat,
}

impl Screenshot {
    /// Exact byte count of the screenshot, if its dimensions are valid.
    pub fn byte_count(self) -> Result<u32, Error> {
        if self.width == 0 || self.height == 0 {
            return Err(Error::InvalidMessage);
        }
        let bytes_per_pixel = match self.format {
            PixelFormat::Rgb565 => 2,
            PixelFormat::Rgba8888 => 4,
        };
        (u32::from(self.width) * u32::from(self.height))
            .checked_mul(bytes_per_pixel)
            .ok_or(Error::TooLarge)
    }
}

/// One part of a debugging result. A screenshot sends its metadata first
/// and then its pixels. Other operations can send a UTF-8 JSON result as data.
/// Concatenate data chunks before interpreting text or pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response<'a> {
    Screenshot(Screenshot),
    Data(&'a [u8]),
}

impl<'a> Response<'a> {
    const SCREENSHOT: u8 = 1;
    const DATA: u8 = 2;

    pub(crate) fn encode(self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self {
            Self::Screenshot(screenshot) => {
                screenshot.byte_count()?;
                writer.bytes(&[Self::SCREENSHOT, screenshot.format as u8])?;
                writer.bytes(&screenshot.width.to_le_bytes())?;
                writer.bytes(&screenshot.height.to_le_bytes())
            }
            Self::Data(data) => {
                if data.is_empty() {
                    return Err(Error::InvalidMessage);
                }
                if data.len() > MAXIMUM_DATA {
                    return Err(Error::TooLarge);
                }
                writer.bytes(&[Self::DATA])?;
                writer.bytes(data)
            }
        }
    }

    pub(crate) fn decode(reader: &mut Reader<'a>) -> Result<Self, Error> {
        Ok(match reader.byte()? {
            Self::SCREENSHOT => {
                let format = match reader.byte()? {
                    0 => PixelFormat::Rgb565,
                    1 => PixelFormat::Rgba8888,
                    _ => return Err(Error::InvalidMessage),
                };
                let screenshot = Screenshot {
                    format,
                    width: u16::from_le_bytes(reader.array()?),
                    height: u16::from_le_bytes(reader.array()?),
                };
                screenshot.byte_count()?;
                Self::Screenshot(screenshot)
            }
            Self::DATA => {
                let data = reader.remaining();
                if data.is_empty() {
                    return Err(Error::InvalidMessage);
                }
                if data.len() > MAXIMUM_DATA {
                    return Err(Error::TooLarge);
                }
                Self::Data(data)
            }
            _ => return Err(Error::InvalidMessage),
        })
    }
}
