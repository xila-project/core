#![cfg(all(target_os = "linux", feature = "vfs"))]

//! Proof: a test-only loopback byte device is mounted as `/devices/uart/test0`
//! and driven only through the VFS `File` API.

extern crate alloc;

mod support;

use alloc::vec::Vec;
use portable_atomic::{AtomicUsize, Ordering};

use drivers_peripherals::{PeripheralHandle, mount_peripheral};
use file_system::{ControlCommand, ControlCommandIdentifier, Position};
use io_error::Kind;
use shared::AnyByLayout;
use support::{initialize, open};

file_system::define_command!(BYTES_QUEUED, Read, device::kind::UART, 0, (), usize);

/// Test-only FIFO: whatever is written is read back in order.
#[derive(Default)]
struct Loopback {
    queue: Vec<u8>,
}

impl PeripheralHandle for Loopback {
    fn read(&mut self, buffer: &mut [u8]) -> io_error::Result<usize> {
        let count = buffer.len().min(self.queue.len());
        buffer[..count].copy_from_slice(&self.queue[..count]);
        self.queue.drain(..count);
        Ok(count)
    }

    fn write(&mut self, buffer: &[u8]) -> io_error::Result<usize> {
        self.queue.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        _input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> io_error::Result<()> {
        if command != BYTES_QUEUED::IDENTIFIER {
            return Err(Kind::Unsupported);
        }
        let output = BYTES_QUEUED::cast_output(output)?;
        *output = self.queue.len();
        Ok(())
    }
}

#[task::test]
async fn mounted_loopback_is_exclusive_and_round_trips_bytes() {
    let (task, vfs) = initialize().await;
    let path = "/devices/uart/test0";

    vfs.create_directory(task, &file_system::Path::DEVICES)
        .await
        .unwrap();
    vfs.create_directory(task, &file_system::Path::UART_DEVICES)
        .await
        .unwrap();

    mount_peripheral(vfs, task, path, Loopback::default())
        .await
        .unwrap();

    let mut file = open(vfs, task, path).await.unwrap();

    // A second opening while the first is held is refused.
    assert_eq!(open(vfs, task, path).await.err(), Some(Kind::ResourceBusy));

    assert_eq!(file.write(b"ping").await.unwrap(), 4);
    assert_eq!(file.control(BYTES_QUEUED, &()).await.unwrap(), 4);

    file.set_position(&Position::Start(0)).await.unwrap();
    let mut buffer = [0u8; 4];
    assert_eq!(file.read(&mut buffer).await.unwrap(), 4);
    assert_eq!(&buffer, b"ping");

    file.close(vfs).await.unwrap();

    // Closing releases the device, so it can be opened again.
    let mut reopened = open(vfs, task, path).await.unwrap();
    assert_eq!(reopened.write(b"pong").await.unwrap(), 4);
    reopened.close(vfs).await.unwrap();
}

/// Handle that counts how often it is dropped, like a controller that reserves hardware.
struct DropCounter(&'static AtomicUsize);

impl Drop for DropCounter {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl PeripheralHandle for DropCounter {
    fn read(&mut self, _buffer: &mut [u8]) -> io_error::Result<usize> {
        Ok(0)
    }

    fn write(&mut self, buffer: &[u8]) -> io_error::Result<usize> {
        Ok(buffer.len())
    }
}

#[task::test]
async fn failed_mount_drops_the_handle_and_successful_mount_keeps_it() {
    let (task, vfs) = initialize().await;
    let path = "/devices/uart/test1";

    vfs.create_directory(task, &file_system::Path::DEVICES)
        .await
        .unwrap();
    vfs.create_directory(task, &file_system::Path::UART_DEVICES)
        .await
        .unwrap();

    static FIRST: AtomicUsize = AtomicUsize::new(0);
    mount_peripheral(vfs, task, path, DropCounter(&FIRST))
        .await
        .unwrap();
    assert_eq!(FIRST.load(Ordering::SeqCst), 0);

    // The path is occupied: the mount fails and releases the second handle.
    static SECOND: AtomicUsize = AtomicUsize::new(0);
    assert_eq!(
        mount_peripheral(vfs, task, path, DropCounter(&SECOND))
            .await
            .err(),
        Some(Kind::AlreadyExists)
    );
    assert_eq!(SECOND.load(Ordering::SeqCst), 1);

    // The failed mount did not disturb the published device.
    assert_eq!(FIRST.load(Ordering::SeqCst), 0);
    let mut file = open(vfs, task, path).await.unwrap();
    assert_eq!(file.write(b"x").await.unwrap(), 1);
    file.close(vfs).await.unwrap();
    assert_eq!(FIRST.load(Ordering::SeqCst), 0);

    // An invalid path fails before the registration and also releases the handle.
    static THIRD: AtomicUsize = AtomicUsize::new(0);
    assert!(
        mount_peripheral(vfs, task, "relative", DropCounter(&THIRD))
            .await
            .is_err()
    );
    assert_eq!(THIRD.load(Ordering::SeqCst), 1);
}
