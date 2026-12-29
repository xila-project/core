use embedded_hal::{
    delay::DelayNs,
    digital::{ErrorType as DigitalErrorType, InputPin, OutputPin},
};
use embedded_io::{ErrorKind, ErrorType, Read, Write};
use io_error::Kind;

use super::{
    Bus, GpioBus, MockBus, MockDevice, RomCode, SearchMode, SearchState, UartBus, UartPort, crc8,
};

fn rom(serial: u8) -> RomCode {
    let mut rom = [0x28, serial, 0, 0, 0, 0, 0, 0];
    rom[7] = crc8(&rom[..7]);
    rom
}

#[test]
fn crc_matches_maxim_check_vector() {
    assert_eq!(crc8(b"123456789"), 0xA1);
    assert_eq!(crc8(&[]), 0);
}

#[test]
fn search_visits_all_conflicts_in_wire_order() {
    let mut bus = MockBus::new([
        MockDevice::new(rom(3), 0, true),
        MockDevice::new(rom(1), 0, false),
        MockDevice::new(rom(2), 0, true),
        MockDevice::new(rom(0), 0, false),
    ]);
    for (mode, expected) in [
        (SearchMode::All, &[0, 2, 1, 3][..]),
        (SearchMode::Alarm, &[2, 3][..]),
    ] {
        let mut state = SearchState::Start;
        for &serial in expected {
            assert_eq!(
                bus.search_next(mode, &mut state).unwrap(),
                Some(rom(serial))
            );
        }
        assert_eq!(state, SearchState::Finished);
        assert_eq!(bus.search_next(mode, &mut state).unwrap(), None);
    }
}

#[test]
fn empty_search_and_invalid_crc() {
    let mut bus = MockBus::new([]);
    assert!(!bus.reset().unwrap());
    assert_eq!(bus.skip_rom(), Err(Kind::NotConnected));

    let mut state = SearchState::Start;
    assert_eq!(bus.search_next(SearchMode::All, &mut state), Ok(None));
    let mut bad_rom = rom(1);
    bad_rom[7] ^= 1;
    let mut bus = MockBus::new([MockDevice::new(bad_rom, 0, false)]);
    let mut state = SearchState::Start;
    assert_eq!(bus.search_next(SearchMode::Alarm, &mut state), Ok(None));
    let mut state = SearchState::Start;
    assert_eq!(
        bus.search_next(SearchMode::All, &mut state),
        Err(Kind::CorruptData)
    );
    assert_eq!(state, SearchState::Start);
    assert_eq!(bus.match_rom(bad_rom), Err(Kind::InvalidArgument));
}

fn read_scratchpad(bus: &mut impl Bus) -> [u8; 9] {
    bus.write_byte(0xBE).unwrap();
    core::array::from_fn(|_| bus.read_byte().unwrap())
}

#[test]
fn selection_scratchpad_and_broadcast() {
    let mut bus = MockBus::new([
        MockDevice::new(rom(1), -32, false),
        MockDevice::new(rom(2), 320, false),
    ]);
    bus.match_rom(rom(1)).unwrap();
    for byte in [0x4E, 1, 2, 0x1F] {
        bus.write_byte(byte).unwrap();
    }
    let scratchpad = read_scratchpad(&mut bus);
    assert_eq!(scratchpad[..5], [0xE0, 0xFF, 1, 2, 0x1F]);
    assert_eq!(crc8(&scratchpad), 0);

    bus.match_rom(rom(2)).unwrap();
    assert_eq!(read_scratchpad(&mut bus)[..5], [0x40, 1, 75, 70, 0x7F]);

    bus.skip_rom().unwrap();
    for byte in [0x4E, 3, 4, 0x3F] {
        bus.write_byte(byte).unwrap();
    }
    bus.match_rom(rom(1)).unwrap();
    assert_eq!(read_scratchpad(&mut bus)[2..5], [3, 4, 0x3F]);
    bus.match_rom(rom(2)).unwrap();
    assert_eq!(read_scratchpad(&mut bus)[2..5], [3, 4, 0x3F]);

    bus.match_rom(rom(3)).unwrap();
    assert_eq!(read_scratchpad(&mut bus), [0xFF; 9]);
}

struct Serial<const FRAMES: usize> {
    frames: [(u32, u8, Result<u8, ErrorKind>); FRAMES],
    index: usize,
    baud_rate: u32,
    queued: bool,
    drained: bool,
    configurations: usize,
}

impl<const FRAMES: usize> Serial<FRAMES> {
    fn new(frames: [(u32, u8, Result<u8, ErrorKind>); FRAMES]) -> Self {
        Self {
            frames,
            index: 0,
            baud_rate: 0,
            queued: false,
            drained: false,
            configurations: 0,
        }
    }
}

impl<const FRAMES: usize> ErrorType for Serial<FRAMES> {
    type Error = ErrorKind;
}

impl<const FRAMES: usize> Read for Serial<FRAMES> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Self::Error> {
        assert!(self.queued && self.drained);
        let received = self.frames[self.index].2;
        self.index += 1;
        self.queued = false;
        buffer[0] = received?;
        Ok(1)
    }
}

impl<const FRAMES: usize> Write for Serial<FRAMES> {
    fn write(&mut self, buffer: &[u8]) -> Result<usize, Self::Error> {
        assert!(!self.queued);
        let (baud_rate, sent, _) = self.frames[self.index];
        assert_eq!((self.baud_rate, buffer), (baud_rate, &[sent][..]));
        self.queued = true;
        self.drained = false;
        Ok(1)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.drained = true;
        Ok(())
    }
}

impl<const FRAMES: usize> UartPort for Serial<FRAMES> {
    fn set_baud_rate(&mut self, baud_rate: u32) -> Result<(), Self::Error> {
        assert!(!self.queued);
        self.baud_rate = baud_rate;
        self.configurations += 1;
        Ok(())
    }
}

#[test]
fn uart_uses_reset_frames_and_least_significant_bit_first() {
    let slot = 115_200;
    let mut bus = UartBus::new(Serial::new([
        (9_600, 0xF0, Ok(0xF0)),
        (9_600, 0xF0, Ok(0xE0)),
        (slot, 0xFF, Ok(0xFF)),
        (slot, 0x00, Ok(0x00)),
        (slot, 0xFF, Ok(0xFF)),
        (slot, 0x00, Ok(0x00)),
        (slot, 0x00, Ok(0x00)),
        (slot, 0x00, Ok(0x00)),
        (slot, 0x00, Ok(0x00)),
        (slot, 0xFF, Ok(0xFF)),
        (slot, 0xFF, Ok(0xFE)),
        (slot, 0xFF, Ok(0xFF)),
        (9_600, 0xF0, Ok(0x00)),
    ]));
    assert!(!bus.reset().unwrap());
    assert!(bus.reset().unwrap());
    bus.write_byte(0x85).unwrap();
    assert!(!bus.read_bit().unwrap());
    assert!(bus.read_bit().unwrap());
    assert_eq!(bus.reset(), Err(Kind::InputOutput));
    let serial = bus.into_inner();
    assert_eq!(serial.index, serial.frames.len());
    assert_eq!(serial.configurations, 3);
}

#[test]
fn uart_restores_receive_configuration_after_timeout() {
    let mut bus = UartBus::new(Serial::new([
        (9_600, 0xF0, Err(ErrorKind::TimedOut)),
        (9_600, 0xF0, Ok(0xE0)),
    ]));
    assert_eq!(bus.reset(), Err(Kind::TimedOut));
    assert_eq!(bus.reset(), Ok(true));
    assert_eq!(bus.into_inner().configurations, 2);
}

struct Pin {
    high: bool,
    samples: [bool; 4],
    reads: usize,
}

impl DigitalErrorType for Pin {
    type Error = core::convert::Infallible;
}

impl InputPin for Pin {
    fn is_high(&mut self) -> Result<bool, Self::Error> {
        assert!(self.high);
        let sample = self.samples[self.reads];
        self.reads += 1;
        Ok(sample)
    }

    fn is_low(&mut self) -> Result<bool, Self::Error> {
        self.is_high().map(|high| !high)
    }
}

impl OutputPin for Pin {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        assert!(self.high);
        self.high = false;
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Self::Error> {
        self.high = true;
        Ok(())
    }
}

struct Delay {
    expected: [u32; 10],
    index: usize,
}

impl DelayNs for Delay {
    fn delay_ns(&mut self, nanoseconds: u32) {
        assert_eq!(nanoseconds, self.expected[self.index] * 1_000);
        self.index += 1;
    }
}

#[test]
fn gpio_uses_standard_speed_reset_and_slots() {
    let pin = Pin {
        high: false,
        samples: [true, false, true, true],
        reads: 0,
    };
    let delay = Delay {
        expected: [480, 70, 410, 6, 9, 55, 60, 10, 6, 64],
        index: 0,
    };
    let mut bus = GpioBus::new(pin, delay).unwrap();
    assert!(bus.reset().unwrap());
    assert!(bus.read_bit().unwrap());
    bus.write_bit(false).unwrap();
    bus.write_bit(true).unwrap();
    let (pin, delay) = bus.into_inner();
    assert!(pin.high);
    assert_eq!(pin.reads, pin.samples.len());
    assert_eq!(delay.index, delay.expected.len());
}

#[test]
fn search_rejects_a_disappearing_branch() {
    let mut bus = MockBus::new([
        MockDevice::new(rom(0), 0, false),
        MockDevice::new(rom(1), 0, false),
    ]);
    let mut state = SearchState::Start;
    assert_eq!(
        bus.search_next(SearchMode::All, &mut state),
        Ok(Some(rom(0)))
    );
    let previous = state;

    let mut bus = MockBus::new([MockDevice::new(rom(0), 0, false)]);
    assert_eq!(
        bus.search_next(SearchMode::All, &mut state),
        Err(Kind::ProtocolError)
    );
    assert_eq!(state, previous);

    let mut bus = MockBus::new([]);
    assert_eq!(
        bus.search_next(SearchMode::All, &mut state),
        Err(Kind::NotConnected)
    );
    assert_eq!(state, previous);
    assert_eq!(bus.match_rom(rom(0)), Err(Kind::NotConnected));
}
