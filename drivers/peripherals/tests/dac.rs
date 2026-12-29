#![cfg(all(target_os = "linux", feature = "dac"))]

//! DAC device nodes expose a single output through the VFS file API.

extern crate alloc;

mod support;

use alloc::boxed::Box;

use device::dac::{ABI_VERSION, DISABLE, GET_INFO, InfoAbi, VersionAbi};
use drivers_peripherals::{DeviceClass, dac::DacHandle};
use io_error::Kind;
use peripherals::dac::{DacController, DacMock, Error};
use support::{initialize, open};

fn version() -> VersionAbi {
    VersionAbi {
        version: ABI_VERSION,
        reserved: 0,
    }
}

/// Shares one mock between the test and the mounted node, so the test can
/// read back what the node forwarded to the controller.
struct SharedDac(&'static DacMock);

impl DacController for SharedDac {
    fn resolution_bits(&self) -> u8 {
        self.0.resolution_bits()
    }

    fn set_value(&self, value: u16) -> Result<(), Error> {
        self.0.set_value(value)
    }

    fn disable(&self) -> Result<(), Error> {
        self.0.disable()
    }
}

#[task::test]
async fn writes_set_the_output_code_and_disable_clears_it() {
    let (task, vfs) = initialize().await;
    let mock: &'static DacMock = Box::leak(Box::new(DacMock::new(8)));
    DacHandle::new(SharedDac(mock))
        .mount(vfs, task, "dac0")
        .await
        .unwrap();

    let mut file = open(vfs, task, "/devices/dac/dac0").await.unwrap();

    assert_eq!(file.write(&[0xA5, 0x00]).await.unwrap(), 2);
    assert_eq!(mock.value(), Some(0xA5));
    // Full scale of an 8-bit output is accepted, one code above is not.
    assert_eq!(file.write(&[0xFF, 0x00]).await.unwrap(), 2);
    assert_eq!(mock.value(), Some(0xFF));
    assert_eq!(
        file.write(&[0x00, 0x01]).await.err(),
        Some(Kind::InvalidArgument)
    );
    assert_eq!(mock.value(), Some(0xFF));
    assert_eq!(file.write(&[0xA5]).await.err(), Some(Kind::InvalidArgument));
    assert_eq!(file.read(&mut [0; 2]).await.err(), Some(Kind::Unsupported));

    file.control(DISABLE, &version()).await.unwrap();
    assert_eq!(mock.value(), None);
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn info_reports_resolution_and_rejects_bad_abi_headers() {
    let (task, vfs) = initialize().await;
    let dac = DacMock::new(12);
    DacHandle::new(dac).mount(vfs, task, "dac1").await.unwrap();

    let mut file = open(vfs, task, "/devices/dac/dac1").await.unwrap();
    assert_eq!(
        file.control(GET_INFO, &version()).await.unwrap(),
        InfoAbi {
            version: ABI_VERSION,
            resolution_bits: 12,
            reserved: 0,
        }
    );
    assert_eq!(
        file.control(
            DISABLE,
            &VersionAbi {
                version: ABI_VERSION + 1,
                reserved: 0,
            }
        )
        .await
        .err(),
        Some(Kind::InvalidArgument)
    );
    assert_eq!(
        file.control(
            GET_INFO,
            &VersionAbi {
                version: ABI_VERSION,
                reserved: 1,
            }
        )
        .await
        .err(),
        Some(Kind::InvalidArgument)
    );
    assert_eq!(
        file.control(UnknownCommand, &version()).await.err(),
        Some(Kind::Unsupported)
    );

    file.close(vfs).await.unwrap();
}

/// A DAC control command number that the node does not implement.
#[derive(Clone, Copy, Debug)]
struct UnknownCommand;

impl file_system::ControlCommand for UnknownCommand {
    type Input = VersionAbi;
    type Output = VersionAbi;

    const IDENTIFIER: file_system::ControlCommandIdentifier =
        file_system::ControlCommandIdentifier::new_write::<VersionAbi, VersionAbi>(
            device::kind::DAC,
            0x7F,
        );
}
