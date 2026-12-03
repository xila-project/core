use super::{ALARM_SEARCH, Bus, Error, MATCH_ROM, RomCode, SEARCH_ROM, SKIP_ROM, crc8};

/// A simulated device with a ROM code and a DS18B20-style scratchpad.
pub struct MockDevice {
    rom: RomCode,
    alarm: bool,
    scratchpad: [u8; 8],
}

impl MockDevice {
    /// Sets the temperature in units of 1/16 degree Celsius and the alarm
    /// status used by Alarm Search. The caller supplies the complete ROM code.
    pub const fn new(rom: RomCode, temperature: i16, alarm: bool) -> Self {
        let [low, high] = temperature.to_le_bytes();
        Self {
            rom,
            alarm,
            scratchpad: [low, high, 75, 70, 0x7F, 0xFF, 0x0C, 0x10],
        }
    }

    fn scratchpad_byte(&self, index: usize) -> u8 {
        if index == self.scratchpad.len() {
            crc8(&self.scratchpad)
        } else {
            self.scratchpad[index]
        }
    }
}

enum State {
    Idle,
    RomCommand,
    Match { rom: RomCode, length: usize },
    Search { index: usize, reads: u8 },
    FunctionCommand,
    ReadScratchpad(usize),
    WriteScratchpad(usize),
}

/// A simulated bus. Implements ROM search and selection, Read Scratchpad
/// (0xBE), and Write Scratchpad (0x4E). The temperature and alarm status are
/// fixed. When multiple devices respond, a zero from any device pulls the
/// simulated line low.
pub struct MockBus<const DEVICES: usize> {
    devices: [MockDevice; DEVICES],
    active: [bool; DEVICES],
    state: State,
    write_byte: u8,
    write_index: u8,
}

impl<const DEVICES: usize> MockBus<DEVICES> {
    pub const fn new(devices: [MockDevice; DEVICES]) -> Self {
        Self {
            devices,
            active: [false; DEVICES],
            state: State::Idle,
            write_byte: 0,
            write_index: 0,
        }
    }

    fn accept_byte(&mut self, byte: u8) {
        self.state = match self.state {
            State::RomCommand => match byte {
                MATCH_ROM => State::Match {
                    rom: [0; 8],
                    length: 0,
                },
                SKIP_ROM => State::FunctionCommand,
                SEARCH_ROM | ALARM_SEARCH => {
                    for (device, active) in self.devices.iter().zip(&mut self.active) {
                        *active = byte == SEARCH_ROM || device.alarm;
                    }
                    State::Search { index: 0, reads: 0 }
                }
                _ => State::Idle,
            },
            State::Match {
                mut rom,
                mut length,
            } => {
                rom[length] = byte;
                length += 1;
                if length == rom.len() {
                    for (device, active) in self.devices.iter().zip(&mut self.active) {
                        *active = device.rom == rom;
                    }
                    State::FunctionCommand
                } else {
                    State::Match { rom, length }
                }
            }
            State::FunctionCommand => match byte {
                0xBE => State::ReadScratchpad(0),
                0x4E => State::WriteScratchpad(2),
                _ => State::Idle,
            },
            State::WriteScratchpad(index) => {
                for (device, active) in self.devices.iter_mut().zip(self.active.iter().copied()) {
                    if active {
                        device.scratchpad[index] = byte;
                    }
                }
                if index == 4 {
                    State::FunctionCommand
                } else {
                    State::WriteScratchpad(index + 1)
                }
            }
            _ => State::Idle,
        };
    }

    fn active_devices(&self) -> impl Iterator<Item = &MockDevice> {
        self.devices
            .iter()
            .zip(self.active.iter().copied())
            .filter_map(|(device, active)| active.then_some(device))
    }
}

impl<const DEVICES: usize> Bus for MockBus<DEVICES> {
    fn reset(&mut self) -> Result<bool, Error> {
        self.active.fill(true);
        self.state = State::RomCommand;
        self.write_byte = 0;
        self.write_index = 0;
        Ok(DEVICES != 0)
    }

    fn read_bit(&mut self) -> Result<bool, Error> {
        match self.state {
            State::Search { index, reads } if reads < 2 => {
                let bit = self.active_devices().all(|device| {
                    let rom_bit = device.rom[index / 8] & (1 << (index % 8)) != 0;
                    rom_bit ^ (reads == 1)
                });
                self.state = State::Search {
                    index,
                    reads: reads + 1,
                };
                Ok(bit)
            }
            State::Search { .. } => Err(Error::UnexpectedResponse),
            State::ReadScratchpad(index) => {
                let bit = self
                    .active_devices()
                    .all(|device| device.scratchpad_byte(index / 8) & (1 << (index % 8)) != 0);
                self.state = if index == 71 {
                    State::Idle
                } else {
                    State::ReadScratchpad(index + 1)
                };
                Ok(bit)
            }
            _ => Ok(true),
        }
    }

    fn write_bit(&mut self, bit: bool) -> Result<(), Error> {
        if let State::Search { index, reads } = self.state {
            if reads != 2 {
                return Err(Error::UnexpectedResponse);
            }
            for (device, active) in self.devices.iter().zip(&mut self.active) {
                let rom_bit = device.rom[index / 8] & (1 << (index % 8)) != 0;
                *active &= bit == rom_bit;
            }
            self.state = if index == 63 {
                State::FunctionCommand
            } else {
                State::Search {
                    index: index + 1,
                    reads: 0,
                }
            };
        } else {
            self.write_byte |= u8::from(bit) << self.write_index;
            self.write_index += 1;
            if self.write_index == 8 {
                self.accept_byte(self.write_byte);
                self.write_byte = 0;
                self.write_index = 0;
            }
        }
        Ok(())
    }
}
