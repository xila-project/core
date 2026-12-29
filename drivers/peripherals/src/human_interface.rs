//! Human interface emulation device node (`/devices/human_interface/emulation`).
//!
//! [`HumanInterfaceHandle`] adapts a `peripherals::human_interface::HumanInterfaceController`
//! to [`PeripheralHandle`]. The node is write-only for reports: `read` fails with
//! `Unsupported`, and the connection status is the [`GET_STATUS`] control command, which
//! WebAssembly guests reach through the `fd_control` import of the Wasm host.
//!
//! Applications write 8-byte messages (`device::human_interface::Message`): each `write`
//! holds one or more messages, and a write whose length is not a multiple of 8 fails with
//! `InvalidArgument`. The handle validates the message structure only (length, kind byte,
//! reserved bytes), converts each message to its HID report with [`Report::from_message`]
//! and calls `send_report` with the report identifier and the report bytes without the
//! identifier byte. All validation and error handling live here, not in the transports:
//! USB drivers prefix the identifier byte themselves, and Bluetooth Low Energy HID over
//! GATT sends it out of band, in the Report Reference descriptor.
//!
//! # Control commands (kind `b'h'`)
//!
//! | Number | Command     | Direction | Input        | Output      | Effect                                                      |
//! |--------|-------------|-----------|--------------|-------------|-------------------------------------------------------------|
//! | `0x00` | `GET_STATUS` | Read      | `VersionAbi` | `StatusAbi` | Returns the connection state and the keyboard LED bitmask. |
//!
//! Every struct starts with a `version` field equal to [`ABI_VERSION`] and carries zeroed
//! `reserved` fields. A wrong version or a non-zero reserved field is `InvalidArgument`.

use file_system::{ControlCommand, ControlCommandIdentifier};
use io_error::{Kind, Result};
use peripherals::human_interface::{
    Error as ControllerError, HumanInterfaceController, REPORT_IDENTIFIER_CONSUMER,
    REPORT_IDENTIFIER_KEYBOARD, REPORT_IDENTIFIER_MOUSE, REPORT_IDENTIFIER_SYSTEM,
    REPORT_MAX_BYTES,
};
use shared::AnyByLayout;

use crate::PeripheralHandle;

use device::human_interface::{
    ABI_VERSION, GET_STATUS, KEY_COUNT, MESSAGE_SIZE, Message, Messages, MouseButtons, StatusAbi,
};

/// One HID report: its identifier and its bytes without the identifier byte, matching
/// [`peripherals::human_interface::REPORT_DESCRIPTOR`]. USB lower halves prefix the identifier byte.
/// Bluetooth Low Energy sends it out of band.
pub struct Report {
    identifier: u8,
    bytes: [u8; REPORT_MAX_BYTES],
    length: usize,
}

impl Report {
    /// Convert a message to the bytes in [`peripherals::human_interface::REPORT_DESCRIPTOR`].
    pub fn from_message(message: &Message) -> Self {
        let mut bytes = [0u8; REPORT_MAX_BYTES];
        let (identifier, length) = match message {
            Message::Keyboard { modifiers, keys } => {
                bytes[0] = modifiers.bits();
                bytes[2..2 + KEY_COUNT].copy_from_slice(keys);
                (REPORT_IDENTIFIER_KEYBOARD, 8)
            }
            Message::Consumer { usage } => {
                bytes[..2].copy_from_slice(&usage.to_le_bytes());
                (REPORT_IDENTIFIER_CONSUMER, 2)
            }
            Message::Mouse {
                buttons,
                x,
                y,
                wheel,
                pan,
            } => {
                bytes[0] = buttons.bits() & MouseButtons::ALL.bits();
                bytes[1] = *x as u8;
                bytes[2] = *y as u8;
                bytes[3] = *wheel as u8;
                bytes[4] = *pan as u8;
                (REPORT_IDENTIFIER_MOUSE, 5)
            }
            Message::System { usage } => {
                bytes[0] = *usage;
                (REPORT_IDENTIFIER_SYSTEM, 1)
            }
        };
        Self {
            identifier,
            bytes,
            length,
        }
    }

    /// Report identifier, one of the `REPORT_IDENTIFIER_*` constants.
    pub const fn identifier(&self) -> u8 {
        self.identifier
    }

    /// Report bytes without the identifier byte.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

/// Adapts a human interface controller to [`PeripheralHandle`].
pub struct HumanInterfaceHandle<C>(C);

impl<C: HumanInterfaceController> HumanInterfaceHandle<C> {
    pub const fn new(controller: C) -> Self {
        Self(controller)
    }
}

impl<C> PeripheralHandle for HumanInterfaceHandle<C>
where
    C: HumanInterfaceController + Send,
{
    fn read(&mut self, _buffer: &mut [u8]) -> Result<usize> {
        // Reports are write-only; the status is the GET_STATUS control command.
        Err(Kind::Unsupported)
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        // One pass: decode and send message by message. When a message fails after earlier
        // ones were sent, the accepted byte count is returned; the error is returned only
        // when no message was sent.
        let messages = Messages::new(buffer).map_err(|_| Kind::InvalidArgument)?;
        let mut sent = 0usize;
        for message in messages {
            let result = message
                .map_err(|_| Kind::InvalidArgument)
                .and_then(|message| {
                    let report = Report::from_message(&message);
                    self.0
                        .send_report(report.identifier(), report.bytes())
                        .map_err(map_error)
                });
            match result {
                Ok(()) => sent += 1,
                Err(error) => {
                    if sent == 0 {
                        return Err(error);
                    }
                    return Ok(sent * MESSAGE_SIZE);
                }
            }
        }
        Ok(buffer.len())
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        if command == GET_STATUS::IDENTIFIER {
            let request = GET_STATUS::cast_input(input)?;
            if request.version != ABI_VERSION || request.reserved != 0 {
                return Err(Kind::InvalidArgument);
            }
            *GET_STATUS::cast_output(output)? = StatusAbi {
                version: ABI_VERSION,
                connected: self.0.is_connected() as u8,
                indicators: self.0.indicators(),
                reserved: [0; 4],
            };
            Ok(())
        } else {
            Err(Kind::Unsupported)
        }
    }
}

/// Maps a controller error to the file system error seen by applications.
fn map_error(error: ControllerError) -> Kind {
    match error {
        ControllerError::NotConnected => Kind::NotConnected,
        ControllerError::Busy => Kind::WouldBlock,
        ControllerError::Other => Kind::InputOutput,
    }
}

#[cfg(feature = "vfs")]
impl<C: HumanInterfaceController + Send + 'static> crate::DeviceClass for HumanInterfaceHandle<C> {
    const DIRECTORY: &'static file_system::Path = file_system::Path::HUMAN_INTERFACE_DEVICES;

    /// Only root and the members of the `sudo` group can open the node. The mounting task
    /// must run as root, which then owns the node.
    const GROUP: Option<users::GroupIdentifier> = Some(users::names::SUDO_GROUP_IDENTIFIER);
    const PERMISSIONS: file_system::Permissions = file_system::Permissions::new(
        file_system::Permission::READ_WRITE,
        file_system::Permission::READ_WRITE,
        file_system::Permission::empty(),
        file_system::Special::NONE,
    );
}

#[cfg(test)]
mod tests;
