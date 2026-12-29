#![cfg(all(target_os = "linux", feature = "one_wire", feature = "vfs"))]

mod support;

use device::one_wire::{
    ABI_VERSION, MAX_TRANSFER_BYTES, RESET, SEARCH, SELECT_ROM, SKIP_ROM, SearchInputAbi,
    SelectRomAbi, VersionAbi,
};
use drivers_peripherals::{DeviceClass, one_wire::OneWireHandle};
use io_error::Kind;
use peripherals::one_wire::{MockBus, MockDevice, RomCode, crc8};
use support::{initialize, open};

const VERSION: VersionAbi = VersionAbi {
    version: ABI_VERSION,
    reserved: 0,
};

fn rom(serial: u8) -> RomCode {
    let mut rom = [0x28, serial, 0, 0, 0, 0, 0, 0];
    rom[7] = crc8(&rom[..7]);
    rom
}

#[task::test]
async fn search_and_transfer_through_the_device_node() {
    let (task, vfs) = initialize().await;
    let bus = MockBus::new([
        MockDevice::new(rom(1), 0x1234, false),
        MockDevice::new(rom(2), 320, true),
    ]);
    let path = "/devices/one_wire/one_wire0";
    OneWireHandle::new(bus)
        .mount(vfs, task, "one_wire0")
        .await
        .unwrap();
    let mut file = open(vfs, task, path).await.unwrap();
    assert_eq!(open(vfs, task, path).await.err(), Some(Kind::ResourceBusy));
    assert_eq!(file.write(&[0xBE]).await, Err(Kind::NotConnected));
    assert_eq!(file.control(RESET, &VERSION).await.unwrap().presence, 1);

    let mut request = SearchInputAbi {
        version: ABI_VERSION,
        capacity: 1,
        ..SearchInputAbi::default()
    };
    let first = file.control(SEARCH, &request).await.unwrap();
    assert_eq!(
        (first.version, first.count, first.more),
        (ABI_VERSION, 1, 1)
    );
    assert_eq!(first.roms[0], rom(2));
    assert!(first.roms[1..].iter().all(|rom| *rom == [0; 8]));

    request.continuation = 1;
    let last = file.control(SEARCH, &request).await.unwrap();
    assert_eq!((last.count, last.more, last.roms[0]), (1, 0, rom(1)));
    assert_eq!(
        file.control(SEARCH, &request).await,
        Err(Kind::InvalidArgument)
    );

    request.continuation = 0;
    request.alarm_only = 1;
    let alarm = file.control(SEARCH, &request).await.unwrap();
    assert_eq!((alarm.count, alarm.more, alarm.roms[0]), (1, 0, rom(2)));

    file.control(
        SELECT_ROM,
        &SelectRomAbi {
            version: ABI_VERSION,
            reserved: 0,
            rom: rom(1),
        },
    )
    .await
    .unwrap();
    assert_eq!(file.write(&[0x4E, 7, 8, 0x1F]).await, Ok(4));
    assert_eq!(file.write(&[0xBE]).await, Ok(1));
    let mut scratchpad = [0; 9];
    assert_eq!(file.read(&mut scratchpad).await, Ok(9));
    assert_eq!(scratchpad[..5], [0x34, 0x12, 7, 8, 0x1F]);
    assert_eq!(crc8(&scratchpad), 0);
    file.close(vfs).await.unwrap();

    let mut file = open(vfs, task, path).await.unwrap();
    assert_eq!(file.write(&[0xBE]).await, Err(Kind::NotConnected));
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn skip_reset_and_invalid_search_requests() {
    let (task, vfs) = initialize().await;
    let bus = MockBus::new([MockDevice::new(rom(1), 320, false)]);
    OneWireHandle::new(bus)
        .mount(vfs, task, "one_wire1")
        .await
        .unwrap();
    let mut file = open(vfs, task, "/devices/one_wire/one_wire1")
        .await
        .unwrap();
    file.control(SKIP_ROM, &VERSION).await.unwrap();

    for request in [
        SearchInputAbi {
            version: ABI_VERSION + 1,
            capacity: 1,
            ..SearchInputAbi::default()
        },
        SearchInputAbi {
            version: ABI_VERSION,
            ..SearchInputAbi::default()
        },
    ] {
        assert_eq!(
            file.control(SEARCH, &request).await,
            Err(Kind::InvalidArgument)
        );
    }

    assert_eq!(file.write(&[0xBE]).await, Ok(1));
    let mut bytes = [0; 2];
    assert_eq!(file.read(&mut bytes).await, Ok(2));
    assert_eq!(bytes, 320i16.to_le_bytes());
    let mut buffer = [0; MAX_TRANSFER_BYTES + 1];
    assert_eq!(file.read(&mut buffer).await, Ok(MAX_TRANSFER_BYTES));
    assert_eq!(buffer[MAX_TRANSFER_BYTES], 0);
    assert_eq!(file.read(&mut buffer[MAX_TRANSFER_BYTES..]).await, Ok(1));
    assert_eq!(buffer[MAX_TRANSFER_BYTES], 0xFF);
    file.control(RESET, &VERSION).await.unwrap();
    assert_eq!(file.read(&mut bytes).await, Err(Kind::NotConnected));
    file.close(vfs).await.unwrap();
}
