use core::cell::RefCell;

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
use heapless::{Deque, Vec};

use super::{
    AcceptanceFilter, BusConfiguration, BusState, BusStatus, CanController, Capabilities, Error,
    ErrorKind, Filtering, Frame, Id, Mode, Readiness,
};

/// Classic frame storage for the virtual bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassicFrame {
    identifier: Id,
    remote: bool,
    length: u8,
    data: [u8; 8],
}

impl Frame for ClassicFrame {
    fn new(identifier: impl Into<Id>, data: &[u8]) -> Option<Self> {
        let mut frame = Self::new_remote(identifier, data.len())?;
        frame.remote = false;
        frame.data[..data.len()].copy_from_slice(data);
        Some(frame)
    }

    fn new_remote(identifier: impl Into<Id>, length: usize) -> Option<Self> {
        (length <= 8).then(|| Self {
            identifier: identifier.into(),
            remote: true,
            length: length as u8,
            data: [0; 8],
        })
    }

    fn is_extended(&self) -> bool {
        matches!(self.identifier, Id::Extended(_))
    }

    fn is_remote_frame(&self) -> bool {
        self.remote
    }

    fn id(&self) -> Id {
        self.identifier
    }

    fn dlc(&self) -> usize {
        usize::from(self.length)
    }

    fn data(&self) -> &[u8] {
        if self.remote {
            &[]
        } else {
            &self.data[..self.dlc()]
        }
    }
}

const ACTIVE: BusStatus = BusStatus {
    state: BusState::ErrorActive,
    transmit_error_count: 0,
    receive_error_count: 0,
};

struct Port<const QUEUE: usize, const FILTERS: usize> {
    configuration: BusConfiguration,
    status: BusStatus,
    queue: Deque<ClassicFrame, QUEUE>,
    overrun: bool,
    filters: Vec<AcceptanceFilter, FILTERS>,
    callback: Option<fn()>,
}

impl<const QUEUE: usize, const FILTERS: usize> Port<QUEUE, FILTERS> {
    fn new(configuration: BusConfiguration, callback: Option<fn()>) -> Self {
        Self {
            configuration,
            status: ACTIVE,
            queue: Deque::new(),
            overrun: false,
            filters: Vec::new(),
            callback,
        }
    }

    fn clear_receive_queue(&mut self) {
        self.queue.clear();
        self.overrun = false;
    }

    fn deliver(&mut self, frame: ClassicFrame) -> Option<fn()> {
        if self.status.state == BusState::BusOff
            || (!self.filters.is_empty()
                && !self.filters.iter().any(|filter| filter.matches(frame.id())))
        {
            return None;
        }
        let was_ready = !self.queue.is_empty() || self.overrun;
        let had_overrun = self.overrun;
        self.overrun |= self.queue.push_back(frame).is_err();
        (!was_ready || had_overrun != self.overrun)
            .then_some(self.callback)
            .flatten()
    }
}

/// A fixed-capacity virtual bus for classic CAN. A send delivers immediately
/// to open peers at the same bit rate. Loopback delivers locally in isolation.
/// The bus does not model arbitration or acknowledgements. A full receive
/// queue drops the new frame and reports overrun without blocking the sender.
pub struct MockCanBus<const NODES: usize = 2, const QUEUE: usize = 4, const FILTERS: usize = 4> {
    ports: Mutex<CriticalSectionRawMutex, RefCell<[Option<Port<QUEUE, FILTERS>>; NODES]>>,
}

impl<const NODES: usize, const QUEUE: usize, const FILTERS: usize>
    MockCanBus<NODES, QUEUE, FILTERS>
{
    pub const fn new() -> Self {
        const { assert!(QUEUE > 0) };
        const { assert!(FILTERS <= u16::MAX as usize) };
        Self {
            ports: Mutex::new(RefCell::new([const { None }; NODES])),
        }
    }

    pub fn controller(&self, index: usize) -> Option<MockCanController<'_, NODES, QUEUE, FILTERS>> {
        (index < NODES).then_some(MockCanController {
            bus: self,
            index,
            opened: false,
            callback: None,
        })
    }

    /// Sets the status and counters of an open node to exercise error handling.
    pub fn set_bus_status(&self, index: usize, status: BusStatus) -> Result<(), Error> {
        let callback = self.ports.lock(|ports| {
            let mut ports = ports.borrow_mut();
            let port = ports.get_mut(index).ok_or(Error::InvalidArgument)?;
            let port = port.as_mut().ok_or(Error::Closed)?;
            port.status = status;
            Ok(port.callback)
        })?;
        if let Some(notify) = callback {
            notify();
        }
        Ok(())
    }
}

impl<const NODES: usize, const QUEUE: usize, const FILTERS: usize> Default
    for MockCanBus<NODES, QUEUE, FILTERS>
{
    fn default() -> Self {
        Self::new()
    }
}

pub struct MockCanController<'a, const NODES: usize, const QUEUE: usize, const FILTERS: usize> {
    bus: &'a MockCanBus<NODES, QUEUE, FILTERS>,
    index: usize,
    opened: bool,
    callback: Option<fn()>,
}

impl<const NODES: usize, const QUEUE: usize, const FILTERS: usize>
    MockCanController<'_, NODES, QUEUE, FILTERS>
{
    fn with_port<T>(
        &self,
        operation: impl FnOnce(&mut Port<QUEUE, FILTERS>) -> T,
    ) -> Result<T, Error> {
        if !self.opened {
            return Err(Error::Closed);
        }
        self.bus.ports.lock(|ports| {
            let mut ports = ports.borrow_mut();
            Ok(operation(
                ports[self.index].as_mut().expect("open CAN port"),
            ))
        })
    }
}

impl<const NODES: usize, const QUEUE: usize, const FILTERS: usize> CanController
    for MockCanController<'_, NODES, QUEUE, FILTERS>
{
    type Frame = ClassicFrame;

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            classic: true,
            fd: false,
            maximum_nominal_bit_rate: 1_000_000,
            maximum_data_bit_rate: None,
            hardware_filters: 0,
            hardware_filter_distinguishes_formats: false,
            software_filter_limit: FILTERS as u16,
            normal: true,
            listen_only: true,
            loopback: true,
        }
    }

    fn open(&mut self, configuration: BusConfiguration) -> Result<(), Error> {
        self.capabilities().check_configuration(configuration)?;
        self.bus.ports.lock(|ports| {
            let mut ports = ports.borrow_mut();
            let slot = &mut ports[self.index];
            match slot {
                Some(port) if self.opened => {
                    port.configuration = configuration;
                    port.clear_receive_queue();
                }
                Some(_) => return Err(Error::Busy),
                None => *slot = Some(Port::new(configuration, self.callback)),
            }
            Ok(())
        })?;
        self.opened = true;
        if let Some(notify) = self.callback {
            notify();
        }
        Ok(())
    }

    fn try_transmit(&mut self, frame: &ClassicFrame) -> nb::Result<(), Error> {
        if !self.opened {
            return Err(Error::Closed.into());
        }
        let callbacks = self.bus.ports.lock(|ports| {
            let mut ports = ports.borrow_mut();
            let sender = ports[self.index].as_ref().expect("open CAN port");
            let configuration = sender.configuration;
            if sender.status.state == BusState::BusOff {
                return Err(Error::BusOff);
            }
            if configuration.mode == Mode::ListenOnly {
                return Err(Error::Unsupported);
            }

            let mut callbacks = [None; NODES];
            for (index, port) in ports.iter_mut().enumerate() {
                let Some(port) = port else { continue };
                let connected = if configuration.mode == Mode::Loopback {
                    index == self.index
                } else {
                    index != self.index
                        && port.configuration.mode != Mode::Loopback
                        && port.configuration.nominal_bit_rate == configuration.nominal_bit_rate
                };
                if connected {
                    callbacks[index] = port.deliver(*frame);
                }
            }
            Ok(callbacks)
        })?;
        for notify in callbacks.into_iter().flatten() {
            notify();
        }
        Ok(())
    }

    fn try_receive(&mut self) -> nb::Result<ClassicFrame, Error> {
        self.with_port(|port| {
            if port.status.state == BusState::BusOff {
                return Err(Error::BusOff.into());
            }
            if core::mem::take(&mut port.overrun) {
                return Err(Error::Bus(ErrorKind::Overrun).into());
            }
            port.queue.pop_front().ok_or(nb::Error::WouldBlock)
        })?
    }

    fn readiness(&self) -> Readiness {
        self.with_port(|port| {
            let bus_off = port.status.state == BusState::BusOff;
            Readiness {
                read: !bus_off && (!port.queue.is_empty() || port.overrun),
                write: !bus_off && port.configuration.mode != Mode::ListenOnly,
                error: bus_off || port.overrun,
            }
        })
        .unwrap_or_default()
    }

    fn set_readiness_callback(&mut self, callback: fn()) {
        self.callback = Some(callback);
        if self.opened {
            let _ = self.with_port(|port| port.callback = Some(callback));
        }
    }

    fn set_filters(&mut self, filters: &[AcceptanceFilter]) -> Result<Filtering, Error> {
        let filters = Vec::from_slice(filters).map_err(|_| Error::Unsupported)?;
        let filtering = if filters.is_empty() {
            Filtering::Unfiltered
        } else {
            Filtering::SoftwareFallback
        };
        self.with_port(|port| {
            port.filters = filters;
            port.clear_receive_queue();
        })?;
        Ok(filtering)
    }

    fn bus_status(&self) -> Result<BusStatus, Error> {
        self.with_port(|port| port.status)
    }

    fn recover_bus_off(&mut self) -> Result<(), Error> {
        if self.bus_status()?.state == BusState::BusOff {
            self.bus.set_bus_status(self.index, ACTIVE)?;
        }
        Ok(())
    }
}

impl<const NODES: usize, const QUEUE: usize, const FILTERS: usize> Drop
    for MockCanController<'_, NODES, QUEUE, FILTERS>
{
    fn drop(&mut self) {
        if self.opened {
            self.bus.ports.lock(|ports| {
                ports.borrow_mut()[self.index] = None;
            });
        }
    }
}
