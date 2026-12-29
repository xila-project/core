#![cfg(all(target_os = "linux", feature = "human-interface"))]
#![allow(
    clippy::disallowed_types,
    reason = "host-only test uses std::sync::Arc"
)]

//! Human interface emulation node: a recording controller is mounted as
//! `/devices/human_interface/emulation` and driven through the VFS `File` API: writes of
//! 8-byte messages become HID reports, invalid writes fail, reads are unsupported and the
//! `GET_STATUS` control command returns the connection state and keyboard indicators.

extern crate alloc;

mod support;

use std::sync::{Arc, Mutex};

use device::human_interface::{
    ABI_VERSION, EMULATION_PATH, GET_STATUS, INDICATOR_CAPS_LOCK, MESSAGE_SIZE, Message, Modifiers,
    MouseButtons, StatusAbi, VersionAbi, keyboard, system,
};
use drivers_peripherals::{DeviceClass, human_interface::HumanInterfaceHandle};
use io_error::Kind;
use peripherals::human_interface::{
    Error as ControllerError, HumanInterfaceController, REPORT_IDENTIFIER_CONSUMER,
    REPORT_IDENTIFIER_KEYBOARD, REPORT_IDENTIFIER_MOUSE,
};
use support::{initialize, open};
use users::{
    GroupIdentifier, UserIdentifier,
    names::{SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME},
};

#[derive(Default)]
struct Recorded {
    /// Every report received, as (identifier, bytes).
    reports: Vec<(u8, Vec<u8>)>,
    connected: bool,
    indicators: u8,
    fail_with: Option<ControllerError>,
}

/// `Send` controller with shared state, so a test can inspect what the mounted node sent.
#[derive(Clone, Default)]
struct SharedController {
    state: Arc<Mutex<Recorded>>,
}

impl HumanInterfaceController for SharedController {
    fn send_report(&mut self, identifier: u8, report: &[u8]) -> Result<(), ControllerError> {
        let mut state = self.state.lock().unwrap();
        if let Some(error) = state.fail_with {
            return Err(error);
        }
        state.reports.push((identifier, report.to_vec()));
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.state.lock().unwrap().connected
    }

    fn indicators(&self) -> u8 {
        self.state.lock().unwrap().indicators
    }
}

fn version() -> VersionAbi {
    VersionAbi {
        version: ABI_VERSION,
        reserved: 0,
    }
}

#[task::test]
async fn mounted_node_forwards_messages_as_reports_and_rejects_invalid_writes() {
    let (task, vfs) = initialize().await;

    let controller = SharedController::default();
    controller.state.lock().unwrap().connected = true;
    controller.state.lock().unwrap().indicators = INDICATOR_CAPS_LOCK;
    HumanInterfaceHandle::new(controller.clone())
        .mount(vfs, task, "emulation")
        .await
        .unwrap();

    let mut file = open(vfs, task, EMULATION_PATH).await.unwrap();

    // A second opening of the same node is refused while the first is held.
    assert_eq!(
        open(vfs, task, EMULATION_PATH).await.err(),
        Some(Kind::ResourceBusy)
    );

    // One write holds several 8-byte messages; each becomes one report.
    let mut buffer = [0u8; 3 * MESSAGE_SIZE];
    buffer[..MESSAGE_SIZE].copy_from_slice(
        &Message::Keyboard {
            modifiers: Modifiers::LEFT_CONTROL | Modifiers::LEFT_SHIFT,
            keys: [keyboard::A, keyboard::ENTER, 0, 0, 0, 0],
        }
        .encode(),
    );
    buffer[MESSAGE_SIZE..2 * MESSAGE_SIZE].copy_from_slice(
        &Message::Mouse {
            buttons: MouseButtons::LEFT,
            x: -10,
            y: 20,
            wheel: 1,
            pan: 0,
        }
        .encode(),
    );
    buffer[2 * MESSAGE_SIZE..].copy_from_slice(
        &Message::Consumer {
            usage: device::human_interface::consumer::VOLUME_UP,
        }
        .encode(),
    );
    assert_eq!(file.write(&buffer).await.unwrap(), buffer.len());

    {
        let state = controller.state.lock().unwrap();
        let reports = &state.reports;
        assert_eq!(reports.len(), 3);
        assert_eq!(reports[0].0, REPORT_IDENTIFIER_KEYBOARD);
        assert_eq!(
            reports[0].1,
            vec![0b0000_0011, 0x00, keyboard::A, keyboard::ENTER, 0, 0, 0, 0]
        );
        assert_eq!(reports[1].0, REPORT_IDENTIFIER_MOUSE);
        assert_eq!(reports[1].1, vec![0x01, 0xF6, 0x14, 0x01, 0x00]);
        assert_eq!(reports[2].0, REPORT_IDENTIFIER_CONSUMER);
        assert_eq!(reports[2].1, vec![0xE9, 0x00]);
    }

    // Invalid writes fail with an invalid-argument error and send nothing.
    assert_eq!(
        file.write(&[0u8; MESSAGE_SIZE - 1]).await.err(),
        Some(Kind::InvalidArgument)
    );
    let mut unknown_kind = Message::System { usage: 0 }.encode();
    unknown_kind[0] = 99;
    assert_eq!(
        file.write(&unknown_kind).await.err(),
        Some(Kind::InvalidArgument)
    );
    // A valid message followed by an invalid one returns the accepted byte count;
    // the first report was already sent.
    let mut mixed = [0u8; 2 * MESSAGE_SIZE];
    mixed[..MESSAGE_SIZE].copy_from_slice(&Message::System { usage: 0 }.encode());
    mixed[MESSAGE_SIZE] = 200;
    assert_eq!(file.write(&mixed).await.unwrap(), MESSAGE_SIZE);
    assert_eq!(controller.state.lock().unwrap().reports.len(), 4);

    // Reads are unsupported: the node is write-only for reports.
    let mut read_buffer = [0u8; 8];
    assert_eq!(
        file.read(&mut read_buffer).await.err(),
        Some(Kind::Unsupported)
    );

    // The status comes from the GET_STATUS control command.
    let status = file.control(GET_STATUS, &version()).await.unwrap();
    assert_eq!(
        status,
        StatusAbi {
            version: ABI_VERSION,
            connected: 1,
            indicators: INDICATOR_CAPS_LOCK,
            reserved: [0; 4],
        }
    );
    assert_eq!(
        file.control(
            GET_STATUS,
            &VersionAbi {
                version: ABI_VERSION + 1,
                reserved: 0
            }
        )
        .await
        .err(),
        Some(Kind::InvalidArgument)
    );

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn controller_failures_map_to_file_system_errors() {
    let (task, vfs) = initialize().await;

    let controller = SharedController::default();
    controller.state.lock().unwrap().fail_with = Some(ControllerError::NotConnected);
    HumanInterfaceHandle::new(controller.clone())
        .mount(vfs, task, "emulation")
        .await
        .unwrap();

    let mut file = open(vfs, task, EMULATION_PATH).await.unwrap();
    assert_eq!(
        file.write(
            &Message::System {
                usage: system::POWER_DOWN
            }
            .encode()
        )
        .await
        .err(),
        Some(Kind::NotConnected)
    );
    assert!(controller.state.lock().unwrap().reports.is_empty());

    controller.state.lock().unwrap().fail_with = Some(ControllerError::Other);
    assert_eq!(
        file.write(
            &Message::System {
                usage: system::POWER_DOWN
            }
            .encode()
        )
        .await
        .err(),
        Some(Kind::InputOutput)
    );

    // A full transport queue surfaces as WouldBlock, not as a silent drop.
    controller.state.lock().unwrap().fail_with = Some(ControllerError::Busy);
    assert_eq!(
        file.write(
            &Message::System {
                usage: system::POWER_DOWN
            }
            .encode()
        )
        .await
        .err(),
        Some(Kind::WouldBlock)
    );

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn mounting_twice_or_with_a_bad_name_is_refused() {
    let (task, vfs) = initialize().await;

    HumanInterfaceHandle::new(SharedController::default())
        .mount(vfs, task, "emulation")
        .await
        .unwrap();
    assert!(
        HumanInterfaceHandle::new(SharedController::default())
            .mount(vfs, task, "emulation")
            .await
            .is_err()
    );
    for bad_name in ["", ".", "..", "a/b"] {
        assert_eq!(
            HumanInterfaceHandle::new(SharedController::default())
                .mount(vfs, task, bad_name)
                .await
                .err(),
            Some(Kind::InvalidPath)
        );
    }
}

#[task::test]
async fn only_the_sudo_group_opens_the_node() {
    let (task, vfs) = initialize().await;
    HumanInterfaceHandle::new(SharedController::default())
        .mount(vfs, task, "emulation")
        .await
        .unwrap();
    let node = vfs.get_statistics(&EMULATION_PATH).await.unwrap();
    assert_eq!(node.user, UserIdentifier::ROOT);
    assert_eq!(node.group, SUDO_GROUP_IDENTIFIER);
    assert_eq!(node.permissions.as_u16(), 0o660);

    let member = UserIdentifier::new(1000);
    let user = UserIdentifier::new(1001);
    let users = vfs.users_manager();
    for (identifier, name) in [(member, "member"), (user, "user")] {
        users
            .add_user(identifier, name, GroupIdentifier::ROOT, "/")
            .unwrap();
    }
    users
        .add_group(SUDO_GROUP_IDENTIFIER, SUDO_GROUP_NAME, &[member])
        .unwrap();
    // The formatted file system has no permission for other users.
    for directory in ["/", "/devices", "/devices/human_interface"] {
        vfs.set_permissions(task, directory, file_system::Permissions::DIRECTORY_DEFAULT)
            .await
            .unwrap();
    }

    vfs.task_manager().set_user(task, user).unwrap();
    assert_eq!(
        open(vfs, task, EMULATION_PATH).await.err(),
        Some(Kind::PermissionDenied)
    );
    vfs.task_manager().set_user(task, member).unwrap();
    let file = open(vfs, task, EMULATION_PATH).await.unwrap();
    file.close(vfs).await.unwrap();
}
