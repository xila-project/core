#![cfg(all(target_os = "linux", feature = "i2c"))]

//! I2C device nodes backed by `MockI2cController`, driven through the VFS `File` API
//! and the I2C control commands.

extern crate alloc;

mod support;

use std::sync::Mutex;

use device::i2c::{
    FrequencyOutput, GET_FREQUENCY, MAX_TRANSACTION_LENGTH, MAX_TRANSACTION_SEGMENTS,
    SELECT_ADDRESS, SET_FREQUENCY, SelectAddressInput, SetFrequencyInput, TRANSACTION,
    TRANSACTION_READ, TRANSACTION_WRITE, TransactionInput, TransactionOutput, TransactionSegment,
};
use portable_atomic::{AtomicUsize, Ordering};

use drivers_peripherals::PeripheralHandle;
use drivers_peripherals::{DeviceClass, i2c::I2cHandle};
use file_system::ControlCommand;
use io_error::Kind;
use peripherals::i2c::{
    BusConfig, Capabilities, I2cController, I2cSlave, MockI2cBus, MockI2cController,
};
use shared::AnyByLayout;
use task::TaskIdentifier;
use virtual_file_system::VirtualFileSystem;

use support::{initialize, open};

const CAPABILITIES: Capabilities = Capabilities {
    ten_bit: false,
    max_frequency_hz: 400_000,
};

/// Register-file slave: the first written byte selects the register pointer, and
/// reads return bytes from the pointer onwards.
struct RegisterSlave {
    registers: [u8; 8],
    pointer: usize,
    expect_pointer: bool,
}

impl I2cSlave for RegisterSlave {
    fn start(&mut self, read: bool, _: bool) {
        self.expect_pointer = !read;
    }

    fn write(&mut self, mut data: &[u8]) -> bool {
        if self.expect_pointer
            && let Some((&first, rest)) = data.split_first()
        {
            self.pointer = usize::from(first);
            data = rest;
            self.expect_pointer = false;
        }
        for byte in data {
            self.registers[self.pointer % 8] = *byte;
            self.pointer += 1;
        }
        true
    }

    fn read(&mut self, buffer: &mut [u8]) {
        for byte in buffer {
            *byte = self.registers[self.pointer % 8];
            self.pointer += 1;
        }
    }
}

/// Wraps the mock so the device layer can mount it, which requires `PeripheralHandle: Send`.
struct TestController(MockI2cController<'static, 2>);

impl I2cController for TestController {
    type Bus<'a>
        = MockI2cBus<'a, 'static, 2>
    where
        Self: 'a;

    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }

    fn open(&self, config: BusConfig) -> Result<Self::Bus<'_>, peripherals::i2c::Error> {
        self.0.open(config)
    }
}

fn register_slave(registers: [u8; 8]) -> &'static mut dyn I2cSlave {
    Box::leak(Box::new(RegisterSlave {
        registers,
        pointer: 0,
        expect_pointer: false,
    }))
}

/// Controller with slaves at 0x50 (registers 0x10..0x17) and 0x51 (registers 0x20..0x27).
fn controller() -> TestController {
    let controller = MockI2cController::<2>::new(CAPABILITIES);
    controller
        .attach(
            peripherals::i2c::Address::SevenBit(0x50),
            register_slave([0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17]),
        )
        .unwrap();
    controller
        .attach(
            peripherals::i2c::Address::SevenBit(0x51),
            register_slave([0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27]),
        )
        .unwrap();
    TestController(controller)
}

async fn mount_bus(vfs: &VirtualFileSystem, task: TaskIdentifier, name: &str) {
    I2cHandle::new(controller(), BusConfig::new(100_000))
        .unwrap()
        .mount(vfs, task, name)
        .await
        .unwrap();
}

fn select(ten_bit: u8, address: u16) -> SelectAddressInput {
    SelectAddressInput {
        version: 1,
        ten_bit,
        reserved: 0,
        address,
    }
}

#[task::test]
async fn combined_write_then_read_returns_register_data() {
    let (task, vfs) = initialize().await;
    mount_bus(vfs, task, "bus0").await;
    let mut file = open(vfs, task, "/devices/i2c/bus0").await.unwrap();

    file.control(SELECT_ADDRESS, &select(0, 0x50))
        .await
        .unwrap();

    // Write register pointer 3, repeated START, read two bytes in one call.
    let request = transaction(&[(TRANSACTION_WRITE, 1), (TRANSACTION_READ, 2)], &[3]);
    let output = file.control(TRANSACTION, &request).await.unwrap();
    assert_eq!(output.read_length, 2);
    assert_eq!(&output.read[..2], &[0x13, 0x14]);

    file.close(vfs).await.unwrap();
}

fn transaction(segments: &[(u8, u8)], write: &[u8]) -> TransactionInput {
    let mut input = TransactionInput {
        segment_count: segments.len() as u8,
        ..TransactionInput::default()
    };
    for (segment, &(direction, length)) in input.segments.iter_mut().zip(segments) {
        *segment = TransactionSegment { direction, length };
    }
    input.write[..write.len()].copy_from_slice(write);
    input
}

#[task::test]
async fn transaction_returns_reads_in_segment_order() {
    static OPENS: AtomicUsize = AtomicUsize::new(0);
    let (task, vfs) = initialize().await;
    I2cHandle::new(
        DiscreteController {
            inner: controller(),
            accepted: &[100_000],
            opens: &OPENS,
        },
        BusConfig::new(100_000),
    )
    .unwrap()
    .mount(vfs, task, "transaction")
    .await
    .unwrap();
    let mut file = open(vfs, task, "/devices/i2c/transaction").await.unwrap();
    file.control(SELECT_ADDRESS, &select(0, 0x50))
        .await
        .unwrap();

    let input = transaction(
        &[
            (TRANSACTION_WRITE, 1),
            (TRANSACTION_READ, 1),
            (TRANSACTION_READ, 2),
            (TRANSACTION_WRITE, 1),
            (TRANSACTION_WRITE, 1),
            (TRANSACTION_WRITE, 1),
            (TRANSACTION_READ, 2),
        ],
        &[2, 3, 0xAB, 0xAC],
    );
    let output: TransactionOutput = file.control(TRANSACTION, &input).await.unwrap();
    assert_eq!(output.read_length, 5);
    assert_eq!(&output.read[..5], &[0x12, 0x13, 0x14, 0x15, 0x16]);
    assert!(output.read[5..].iter().all(|&byte| byte == 0));
    assert_eq!(OPENS.load(Ordering::SeqCst), 1);

    let request = transaction(&[(TRANSACTION_WRITE, 1), (TRANSACTION_READ, 2)], &[3]);
    let output = file.control(TRANSACTION, &request).await.unwrap();
    assert_eq!(&output.read[..2], &[0xAB, 0xAC]);
    file.close(vfs).await.unwrap();
}

#[derive(Debug, PartialEq, Eq)]
enum BusEvent {
    Start { read: bool, repeated: bool },
    Write(Vec<u8>),
    Read(usize),
    Stop,
}

struct TraceTarget(&'static Mutex<Vec<BusEvent>>);

impl I2cSlave for TraceTarget {
    fn start(&mut self, read: bool, repeated: bool) {
        self.0
            .lock()
            .unwrap()
            .push(BusEvent::Start { read, repeated });
    }

    fn write(&mut self, data: &[u8]) -> bool {
        self.0.lock().unwrap().push(BusEvent::Write(data.to_vec()));
        data != [0xFF]
    }

    fn read(&mut self, buffer: &mut [u8]) {
        self.0.lock().unwrap().push(BusEvent::Read(buffer.len()));
        buffer.fill(0xAA);
    }

    fn stop(&mut self) {
        self.0.lock().unwrap().push(BusEvent::Stop);
    }
}

async fn mount_traced_bus(
    vfs: &VirtualFileSystem,
    task: TaskIdentifier,
    name: &str,
) -> &'static Mutex<Vec<BusEvent>> {
    let events = Box::leak(Box::new(Mutex::new(Vec::new())));
    let target = Box::leak(Box::new(TraceTarget(events)));
    let controller = MockI2cController::new(CAPABILITIES);
    controller
        .attach(peripherals::i2c::Address::SevenBit(0x50), target)
        .unwrap();
    I2cHandle::new(TestController(controller), BusConfig::new(100_000))
        .unwrap()
        .mount(vfs, task, name)
        .await
        .unwrap();
    events
}

#[task::test]
async fn transaction_at_both_limits_keeps_the_exact_bus_sequence() {
    use BusEvent::{Read, Start, Stop, Write};

    let (task, vfs) = initialize().await;
    let events = mount_traced_bus(vfs, task, "limits").await;
    let mut file = open(vfs, task, "/devices/i2c/limits").await.unwrap();
    file.control(SELECT_ADDRESS, &select(0, 0x50))
        .await
        .unwrap();
    let segment_length = (MAX_TRANSACTION_LENGTH / MAX_TRANSACTION_SEGMENTS) as u8;
    let directions = [
        TRANSACTION_WRITE,
        TRANSACTION_READ,
        TRANSACTION_READ,
        TRANSACTION_WRITE,
        TRANSACTION_WRITE,
        TRANSACTION_READ,
        TRANSACTION_WRITE,
        TRANSACTION_READ,
    ];
    let segments = directions.map(|direction| (direction, segment_length));
    let segment_length = usize::from(segment_length);
    let writes: Vec<u8> = (1..=4)
        .flat_map(|byte| std::iter::repeat_n(byte, segment_length))
        .collect();
    let input = transaction(&segments, &writes);
    let output = file.control(TRANSACTION, &input).await.unwrap();
    assert_eq!(usize::from(output.read_length), 4 * segment_length);
    assert_eq!(
        &output.read[..4 * segment_length],
        &[0xAA; MAX_TRANSACTION_LENGTH / 2]
    );
    assert_eq!(
        *events.lock().unwrap(),
        [
            Start {
                read: false,
                repeated: false
            },
            Write(writes[..segment_length].to_vec()),
            Start {
                read: true,
                repeated: true
            },
            Read(segment_length),
            Read(segment_length),
            Start {
                read: false,
                repeated: true
            },
            Write(writes[segment_length..2 * segment_length].to_vec()),
            Write(writes[2 * segment_length..3 * segment_length].to_vec()),
            Start {
                read: true,
                repeated: true
            },
            Read(segment_length),
            Start {
                read: false,
                repeated: true
            },
            Write(writes[3 * segment_length..].to_vec()),
            Start {
                read: true,
                repeated: true
            },
            Read(segment_length),
            Stop,
        ]
    );
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn data_nack_ends_the_transaction_and_releases_the_bus() {
    use BusEvent::{Read, Start, Stop, Write};

    let (task, vfs) = initialize().await;
    let events = mount_traced_bus(vfs, task, "data-nack").await;
    let mut file = open(vfs, task, "/devices/i2c/data-nack").await.unwrap();
    file.control(SELECT_ADDRESS, &select(0, 0x50))
        .await
        .unwrap();
    let input = transaction(
        &[
            (TRANSACTION_READ, 1),
            (TRANSACTION_WRITE, 1),
            (TRANSACTION_READ, 1),
        ],
        &[0xFF],
    );
    assert_eq!(
        file.control(TRANSACTION, &input).await.err(),
        Some(Kind::InputOutput)
    );

    let mut byte = [0];
    assert_eq!(file.read(&mut byte).await, Ok(1));
    assert_eq!(byte, [0xAA]);
    assert_eq!(
        *events.lock().unwrap(),
        [
            Start {
                read: true,
                repeated: false
            },
            Read(1),
            Start {
                read: false,
                repeated: true
            },
            Write(vec![0xFF]),
            Stop,
            Start {
                read: true,
                repeated: false
            },
            Read(1),
            Stop,
        ]
    );
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn empty_write_transaction_probes_the_selected_address() {
    let (task, vfs) = initialize().await;
    mount_bus(vfs, task, "probe").await;
    let mut file = open(vfs, task, "/devices/i2c/probe").await.unwrap();
    let probe = transaction(&[(TRANSACTION_WRITE, 0)], &[]);

    file.control(SELECT_ADDRESS, &select(0, 0x50))
        .await
        .unwrap();
    assert_eq!(
        file.control(TRANSACTION, &probe).await.unwrap().read_length,
        0
    );

    file.control(SELECT_ADDRESS, &select(0, 0x20))
        .await
        .unwrap();
    assert_eq!(
        file.control(TRANSACTION, &probe).await.err(),
        Some(Kind::NotFound)
    );

    file.close(vfs).await.unwrap();
}

#[test]
fn malformed_transactions_do_not_open_the_bus() {
    static OPENS: AtomicUsize = AtomicUsize::new(0);
    let mut handle = I2cHandle::new(
        DiscreteController {
            inner: controller(),
            accepted: &[100_000],
            opens: &OPENS,
        },
        BusConfig::new(100_000),
    )
    .unwrap();
    handle
        .control(
            SELECT_ADDRESS::IDENTIFIER,
            AnyByLayout::from(&select(0, 0x50)),
            AnyByLayout::from_mutable(&mut ()),
        )
        .unwrap();

    for input in [
        TransactionInput::default(),
        TransactionInput {
            segment_count: (MAX_TRANSACTION_SEGMENTS + 1) as u8,
            ..TransactionInput::default()
        },
        transaction(&[(2, 1)], &[]),
        transaction(&[(TRANSACTION_READ, 0)], &[]),
        transaction(
            &[
                (TRANSACTION_WRITE, 1),
                (TRANSACTION_WRITE, 0),
                (TRANSACTION_READ, 1),
            ],
            &[0],
        ),
        transaction(&[(TRANSACTION_WRITE, 64), (TRANSACTION_READ, 65)], &[]),
        TransactionInput {
            reserved: 1,
            ..transaction(&[(TRANSACTION_READ, 1)], &[])
        },
    ] {
        let result = handle.control(
            TRANSACTION::IDENTIFIER,
            AnyByLayout::from(&input),
            AnyByLayout::from_mutable(&mut TransactionOutput::default()),
        );
        assert_eq!(result, Err(Kind::InvalidArgument));
    }
    assert_eq!(OPENS.load(Ordering::SeqCst), 0);
}

#[task::test]
async fn plain_write_then_read_reaches_selected_address() {
    let (task, vfs) = initialize().await;
    mount_bus(vfs, task, "bus1").await;
    let mut file = open(vfs, task, "/devices/i2c/bus1").await.unwrap();

    file.control(SELECT_ADDRESS, &select(0, 0x51))
        .await
        .unwrap();
    assert_eq!(file.write(&[2]).await.unwrap(), 1);
    let mut buffer = [0u8; 2];
    assert_eq!(file.read(&mut buffer).await.unwrap(), 2);
    assert_eq!(buffer, [0x22, 0x23]);

    // Selecting the other slave changes where the same calls go.
    file.control(SELECT_ADDRESS, &select(0, 0x50))
        .await
        .unwrap();
    assert_eq!(file.write(&[2]).await.unwrap(), 1);
    assert_eq!(file.read(&mut buffer).await.unwrap(), 2);
    assert_eq!(buffer, [0x12, 0x13]);

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn absent_address_is_nacked_and_reported() {
    let (task, vfs) = initialize().await;
    mount_bus(vfs, task, "bus2").await;
    let mut file = open(vfs, task, "/devices/i2c/bus2").await.unwrap();

    file.control(SELECT_ADDRESS, &select(0, 0x20))
        .await
        .unwrap();
    assert_eq!(file.write(&[0]).await.err(), Some(Kind::NotFound));
    let mut buffer = [0u8; 1];
    assert_eq!(file.read(&mut buffer).await.err(), Some(Kind::NotFound));

    file.close(vfs).await.unwrap();
}

#[task::test]
async fn node_is_exclusive_while_open() {
    let (task, vfs) = initialize().await;
    mount_bus(vfs, task, "bus3").await;
    let file = open(vfs, task, "/devices/i2c/bus3").await.unwrap();

    assert_eq!(
        open(vfs, task, "/devices/i2c/bus3").await.err(),
        Some(Kind::ResourceBusy)
    );

    file.close(vfs).await.unwrap();
    open(vfs, task, "/devices/i2c/bus3")
        .await
        .unwrap()
        .close(vfs)
        .await
        .unwrap();
}

#[task::test]
async fn frequency_and_argument_validation() {
    let (task, vfs) = initialize().await;
    mount_bus(vfs, task, "bus4").await;
    let mut file = open(vfs, task, "/devices/i2c/bus4").await.unwrap();

    let frequency: FrequencyOutput = file.control(GET_FREQUENCY, &()).await.unwrap();
    assert_eq!(frequency.frequency_hz, 100_000);
    assert_eq!(frequency.max_frequency_hz, 400_000);
    assert_eq!(frequency.ten_bit_supported, 0);

    file.control(
        SET_FREQUENCY,
        &SetFrequencyInput {
            version: 1,
            reserved: 0,
            frequency_hz: 400_000,
        },
    )
    .await
    .unwrap();

    assert_eq!(
        file.control(
            SET_FREQUENCY,
            &SetFrequencyInput {
                version: 1,
                reserved: 0,
                frequency_hz: 1_000_000,
            },
        )
        .await
        .err(),
        Some(Kind::Unsupported)
    );
    assert_eq!(
        file.control(
            SET_FREQUENCY,
            &SetFrequencyInput {
                version: 2,
                reserved: 0,
                frequency_hz: 100_000,
            },
        )
        .await
        .err(),
        Some(Kind::InvalidArgument)
    );

    // Ten-bit addressing is unsupported by this controller.
    assert_eq!(
        file.control(SELECT_ADDRESS, &select(1, 0x123)).await.err(),
        Some(Kind::Unsupported)
    );
    // Seven-bit addresses above 0x7F are invalid.
    assert_eq!(
        file.control(SELECT_ADDRESS, &select(0, 0x80)).await.err(),
        Some(Kind::InvalidArgument)
    );
    file.close(vfs).await.unwrap();
}

#[task::test]
async fn plain_io_before_address_selection_fails() {
    let (task, vfs) = initialize().await;
    mount_bus(vfs, task, "bus5").await;
    let mut file = open(vfs, task, "/devices/i2c/bus5").await.unwrap();

    assert_eq!(file.write(&[0]).await.err(), Some(Kind::DeviceUnavailable));
    let input = transaction(&[(TRANSACTION_WRITE, 1)], &[0]);
    assert_eq!(
        file.control(TRANSACTION, &input).await.err(),
        Some(Kind::DeviceUnavailable)
    );

    file.close(vfs).await.unwrap();
}

/// Controller that accepts only the listed frequencies, like a TWIM peripheral, and counts
/// how often the bus is opened.
struct DiscreteController {
    inner: TestController,
    accepted: &'static [u32],
    opens: &'static AtomicUsize,
}

impl I2cController for DiscreteController {
    type Bus<'a>
        = MockI2cBus<'a, 'static, 2>
    where
        Self: 'a;

    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn open(&self, config: BusConfig) -> Result<Self::Bus<'_>, peripherals::i2c::Error> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        if !self.accepted.contains(&config.frequency_hz) {
            return Err(peripherals::i2c::Error::Unsupported);
        }
        self.inner.open(config)
    }
}

fn set_frequency(frequency_hz: u32) -> SetFrequencyInput {
    SetFrequencyInput {
        version: 1,
        reserved: 0,
        frequency_hz,
    }
}

#[task::test]
async fn discrete_frequency_is_checked_with_the_controller() {
    static OPENS: AtomicUsize = AtomicUsize::new(0);
    let (task, vfs) = initialize().await;
    I2cHandle::new(
        DiscreteController {
            inner: controller(),
            accepted: &[100_000, 400_000],
            opens: &OPENS,
        },
        BusConfig::new(100_000),
    )
    .unwrap()
    .mount(vfs, task, "bus6")
    .await
    .unwrap();
    let mut file = open(vfs, task, "/devices/i2c/bus6").await.unwrap();
    file.control(SELECT_ADDRESS, &select(0, 0x50))
        .await
        .unwrap();

    // 250 kHz is below the maximum but the controller rejects it.
    assert_eq!(
        file.control(SET_FREQUENCY, &set_frequency(250_000))
            .await
            .err(),
        Some(Kind::Unsupported)
    );
    let frequency: FrequencyOutput = file.control(GET_FREQUENCY, &()).await.unwrap();
    assert_eq!(frequency.frequency_hz, 100_000);

    // The rejected request left the bus usable at the previous frequency.
    assert_eq!(file.write(&[1]).await.unwrap(), 1);

    // An accepted frequency replaces the stored one, and the probe released the bus.
    file.control(SET_FREQUENCY, &set_frequency(400_000))
        .await
        .unwrap();
    let frequency: FrequencyOutput = file.control(GET_FREQUENCY, &()).await.unwrap();
    assert_eq!(frequency.frequency_hz, 400_000);
    assert_eq!(file.write(&[1]).await.unwrap(), 1);

    file.close(vfs).await.unwrap();
}

#[test]
fn zero_length_transfer_does_not_reach_the_controller() {
    static OPENS: AtomicUsize = AtomicUsize::new(0);
    let mut handle = I2cHandle::new(
        DiscreteController {
            inner: controller(),
            accepted: &[100_000],
            opens: &OPENS,
        },
        BusConfig::new(100_000),
    )
    .unwrap();

    // No address is selected: an empty transfer still succeeds, without a bus opening.
    assert_eq!(handle.write(&[]), Ok(0));
    assert_eq!(handle.read(&mut []), Ok(0));
    assert_eq!(OPENS.load(Ordering::SeqCst), 0);

    // A transfer with data needs an address: it fails before the bus opens.
    assert_eq!(handle.write(&[0]), Err(Kind::DeviceUnavailable));
    assert_eq!(OPENS.load(Ordering::SeqCst), 0);
}

#[task::test]
async fn zero_length_file_transfer_returns_zero_for_a_selected_address() {
    static OPENS: AtomicUsize = AtomicUsize::new(0);
    let (task, vfs) = initialize().await;
    I2cHandle::new(
        DiscreteController {
            inner: controller(),
            accepted: &[100_000],
            opens: &OPENS,
        },
        BusConfig::new(100_000),
    )
    .unwrap()
    .mount(vfs, task, "bus7")
    .await
    .unwrap();
    let mut file = open(vfs, task, "/devices/i2c/bus7").await.unwrap();
    file.control(SELECT_ADDRESS, &select(0, 0x20))
        .await
        .unwrap();

    // Nothing answers at 0x20. A transfer with data fails, an empty one does not reach the bus.
    assert_eq!(file.write(&[]).await.unwrap(), 0);
    assert_eq!(file.read(&mut []).await.unwrap(), 0);
    assert_eq!(OPENS.load(Ordering::SeqCst), 0);
    assert_eq!(file.write(&[0]).await.err(), Some(Kind::NotFound));
    assert_eq!(OPENS.load(Ordering::SeqCst), 1);

    file.close(vfs).await.unwrap();
}
