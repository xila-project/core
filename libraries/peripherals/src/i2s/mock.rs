use core::cell::RefCell;

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};

use super::{
    Capabilities, Configuration, Directions, Error, I2sController, Role, Standard, Status,
};

/// Byte ring of `N` bytes.
struct Ring<const N: usize> {
    bytes: [u8; N],
    start: usize,
    length: usize,
}

impl<const N: usize> Ring<N> {
    const fn new() -> Self {
        Self {
            bytes: [0; N],
            start: 0,
            length: 0,
        }
    }

    fn clear(&mut self) {
        self.start = 0;
        self.length = 0;
    }

    /// The contiguous free region after the queued bytes.
    fn free_region(&mut self) -> &mut [u8] {
        let end = (self.start + self.length) % N;
        let free = N - self.length;
        let contiguous = if end >= self.start { N - end } else { free };
        &mut self.bytes[end..end + contiguous.min(free)]
    }

    /// The contiguous queued region at the start of the ring.
    fn queued_region(&self) -> &[u8] {
        let contiguous = self.length.min(N - self.start);
        &self.bytes[self.start..self.start + contiguous]
    }

    fn produce(&mut self, fill: &mut dyn FnMut(&mut [u8]) -> usize) -> usize {
        let mut total = 0;
        loop {
            let region = self.free_region();
            let offered = region.len();
            if offered == 0 {
                break total;
            }
            let written = fill(region).min(offered);
            self.length += written;
            total += written;
            if written < offered {
                break total;
            }
        }
    }

    fn consume(&mut self, drain: &mut dyn FnMut(&[u8]) -> usize) -> usize {
        let mut total = 0;
        loop {
            let region = self.queued_region();
            let offered = region.len();
            if offered == 0 {
                break total;
            }
            let read = drain(region).min(offered);
            self.start = (self.start + read) % N;
            self.length -= read;
            total += read;
            if read < offered {
                break total;
            }
        }
    }
}

struct State<const N: usize> {
    configuration: Configuration,
    running: Directions,
    transmitting: bool,
    transmit: Ring<N>,
    receive: Ring<N>,
    underruns: u32,
    overruns: u32,
    callback: Option<fn()>,
}

/// The simulated wire of an [`I2sMock`]. Tests play the role of the codec:
/// [`Self::transmitted`] takes the samples that the controller sent and
/// [`Self::receive`] gives samples to the controller. Each direction has a
/// buffer of `N` bytes.
pub struct I2sMockLine<const N: usize> {
    state: Mutex<CriticalSectionRawMutex, RefCell<State<N>>>,
}

impl<const N: usize> I2sMockLine<N> {
    pub const fn new() -> Self {
        const { assert!(N > 0, "the I2S mock needs a buffer") };
        Self {
            state: Mutex::new(RefCell::new(State {
                configuration: Configuration {
                    standard: Standard::Philips,
                    role: Role::Controller,
                    sample_rate: 48_000,
                    sample_bits: 16,
                    slot_bits: 16,
                    channels: 2,
                    directions: Directions::TRANSMIT,
                },
                running: Directions::NONE,
                transmitting: false,
                transmit: Ring::new(),
                receive: Ring::new(),
                underruns: 0,
                overruns: 0,
                callback: None,
            })),
        }
    }

    fn with<R>(&self, operation: impl FnOnce(&mut State<N>) -> R) -> R {
        self.state.lock(|state| operation(&mut state.borrow_mut()))
    }

    /// Sends up to `buffer.len()` queued bytes on the wire, as the hardware
    /// does. When the buffer runs empty during transmission, it counts one
    /// underrun and transmission stops until the next write. Returns the
    /// bytes sent.
    pub fn transmitted(&self, buffer: &mut [u8]) -> usize {
        let (sent, callback) = self.with(|state| {
            let mut sent = 0;
            if state.transmitting {
                sent = state.transmit.consume(&mut |region| {
                    let count = region.len().min(buffer.len() - sent);
                    buffer[sent..sent + count].copy_from_slice(&region[..count]);
                    sent += count;
                    count
                });
                if sent < buffer.len() {
                    state.transmitting = false;
                    state.underruns = state.underruns.saturating_add(1);
                }
            }
            (sent, state.callback)
        });
        notify(sent != 0, callback);
        sent
    }

    /// Receives `samples` from the wire. Samples that do not fit are lost
    /// and count one overrun. Returns the bytes stored.
    pub fn receive(&self, samples: &[u8]) -> usize {
        let (stored, callback) = self.with(|state| {
            if !state.running.contains(Directions::RECEIVE) {
                return (0, None);
            }
            let mut stored = 0;
            state.receive.produce(&mut |region| {
                let count = region.len().min(samples.len() - stored);
                region[..count].copy_from_slice(&samples[stored..stored + count]);
                stored += count;
                count
            });
            if stored < samples.len() {
                state.overruns = state.overruns.saturating_add(1);
            }
            (stored, state.callback)
        });
        notify(stored != 0, callback);
        stored
    }
}

impl<const N: usize> Default for I2sMockLine<N> {
    fn default() -> Self {
        Self::new()
    }
}

fn notify(changed: bool, callback: Option<fn()>) {
    if changed && let Some(callback) = callback {
        callback();
    }
}

/// Simulated I2S controller with buffers of `N` bytes, in the controller or
/// the target role, for the four standards, 8 to 32-bit samples and up to 16
/// channels.
pub struct I2sMock<const N: usize> {
    line: &'static I2sMockLine<N>,
}

impl<const N: usize> I2sMock<N> {
    pub const fn new(line: &'static I2sMockLine<N>) -> Self {
        Self { line }
    }
}

impl<const N: usize> I2sController for I2sMock<N> {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            standards: 0b1111,
            roles: 0b11,
            minimum_sample_rate: 1,
            maximum_sample_rate: 192_000,
            sample_bits: 0b1111,
            maximum_channels: 16,
            directions: Directions::BOTH,
            transmit_buffer_bytes: N as u32,
            receive_buffer_bytes: N as u32,
        }
    }

    fn configuration(&self) -> Configuration {
        self.line.with(|state| state.configuration)
    }

    fn configure(&mut self, configuration: Configuration) -> Result<(), Error> {
        self.capabilities().check(&configuration)?;
        self.line.with(|state| {
            if !state.running.is_empty() {
                return Err(Error::Busy);
            }
            state.configuration = configuration;
            Ok(())
        })
    }

    fn start(&mut self) -> Result<(), Error> {
        self.line.with(|state| {
            if !state.running.is_empty() {
                return Err(Error::Busy);
            }
            state.running = state.configuration.directions;
            state.transmit.clear();
            state.receive.clear();
            state.underruns = 0;
            state.overruns = 0;
            Ok(())
        })
    }

    fn stop(&mut self) -> Result<(), Error> {
        let callback = self.line.with(|state| {
            state.running = Directions::NONE;
            state.transmitting = false;
            state.callback
        });
        notify(true, callback);
        Ok(())
    }

    fn status(&self) -> Status {
        self.line.with(|state| Status {
            running: state.running,
            underruns: state.underruns,
            overruns: state.overruns,
        })
    }

    fn writable(&self) -> usize {
        self.line.with(|state| {
            if state.running.contains(Directions::TRANSMIT) {
                N - state.transmit.length
            } else {
                0
            }
        })
    }

    fn readable(&self) -> usize {
        self.line.with(|state| {
            if state.running.contains(Directions::RECEIVE) {
                state.receive.length
            } else {
                0
            }
        })
    }

    fn write_with(&mut self, fill: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<usize, Error> {
        self.line.with(|state| {
            if !state.running.contains(Directions::TRANSMIT) {
                return Err(Error::NotStarted);
            }
            let written = state.transmit.produce(fill);
            state.transmitting |= written != 0;
            Ok(written)
        })
    }

    fn read_with(&mut self, drain: &mut dyn FnMut(&[u8]) -> usize) -> Result<usize, Error> {
        self.line.with(|state| {
            if !state.running.contains(Directions::RECEIVE) {
                return Err(Error::NotStarted);
            }
            Ok(state.receive.consume(drain))
        })
    }

    fn set_readiness_callback(&mut self, callback: fn()) {
        self.line.with(|state| state.callback = Some(callback));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(line: &'static I2sMockLine<8>, directions: Directions) -> I2sMock<8> {
        let mut mock = I2sMock::new(line);
        mock.configure(Configuration {
            directions,
            ..Configuration::default()
        })
        .unwrap();
        mock.start().unwrap();
        mock
    }

    fn copy_from<'a>(source: &'a [u8], offset: &'a mut usize) -> impl FnMut(&mut [u8]) -> usize {
        move |region| {
            let count = region.len().min(source.len() - *offset);
            region[..count].copy_from_slice(&source[*offset..*offset + count]);
            *offset += count;
            count
        }
    }

    #[test]
    fn transmit_wraps_and_counts_underruns() {
        static LINE: I2sMockLine<8> = I2sMockLine::new();
        let mut mock = started(&LINE, Directions::TRANSMIT);

        let mut offset = 0;
        assert_eq!(
            mock.write_with(&mut copy_from(&[1, 2, 3, 4, 5, 6], &mut offset)),
            Ok(6)
        );
        let mut sent = [0; 4];
        assert_eq!(LINE.transmitted(&mut sent), 4);
        assert_eq!(sent, [1, 2, 3, 4]);

        // The free space wraps around the end of the ring.
        assert_eq!(mock.writable(), 6);
        let mut offset = 0;
        let samples = [7, 8, 9, 10, 11, 12, 13];
        assert_eq!(
            mock.write_with(&mut copy_from(&samples, &mut offset)),
            Ok(6)
        );

        let mut sent = [0; 10];
        assert_eq!(LINE.transmitted(&mut sent), 8);
        assert_eq!(&sent[..8], &[5, 6, 7, 8, 9, 10, 11, 12]);
        assert_eq!(mock.status().underruns, 1);

        // Transmission stays stopped until the next write.
        assert_eq!(LINE.transmitted(&mut sent), 0);
        assert_eq!(mock.status().underruns, 1);
    }

    #[test]
    fn receive_counts_overruns_and_stopped_directions_fail() {
        static LINE: I2sMockLine<8> = I2sMockLine::new();
        let mut mock = started(&LINE, Directions::RECEIVE);

        assert_eq!(LINE.receive(&[1; 10]), 8);
        assert_eq!(mock.status().overruns, 1);
        assert_eq!(mock.readable(), 8);
        let mut read = 0;
        assert_eq!(
            mock.read_with(&mut |region| {
                read += region.len();
                region.len()
            }),
            Ok(8)
        );
        assert_eq!(read, 8);
        assert_eq!(mock.write_with(&mut |_| 0), Err(Error::NotStarted));
        assert_eq!(mock.configure(Configuration::default()), Err(Error::Busy));

        mock.stop().unwrap();
        assert_eq!(mock.read_with(&mut |_| 0), Err(Error::NotStarted));
        assert_eq!(LINE.receive(&[1]), 0);
    }

    #[test]
    fn a_new_line_is_stopped_and_empty() {
        let line = I2sMockLine::<8>::default();
        assert_eq!(line.transmitted(&mut [0; 4]), 0);
        assert_eq!(line.receive(&[1]), 0);
    }

    #[test]
    fn state_queries_and_readiness_callback() {
        use core::cell::Cell;

        static LINE: I2sMockLine<8> = I2sMockLine::new();
        static CALLS: Mutex<CriticalSectionRawMutex, Cell<usize>> = Mutex::new(Cell::new(0));
        fn count() {
            CALLS.lock(|calls| calls.set(calls.get() + 1));
        }
        fn calls() -> usize {
            CALLS.lock(|calls| calls.get())
        }

        let mut mock = I2sMock::new(&LINE);
        mock.set_readiness_callback(count);
        let configuration = Configuration {
            directions: Directions::RECEIVE,
            sample_rate: 8_000,
            ..Configuration::default()
        };
        mock.configure(configuration).unwrap();
        assert_eq!(mock.configuration(), configuration);
        assert_eq!(mock.writable(), 0);
        assert_eq!(mock.readable(), 0);

        mock.start().unwrap();
        assert_eq!(mock.start(), Err(Error::Busy));
        assert_eq!(mock.writable(), 0);
        assert_eq!(LINE.receive(&[1, 2]), 2);
        assert_eq!(mock.status().overruns, 0);
        assert_eq!(calls(), 1);

        mock.stop().unwrap();
        assert_eq!(calls(), 2);
        assert_eq!(mock.readable(), 0);
    }
}
