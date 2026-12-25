//! UART device nodes under `/devices/uart/<name>`.
//!
//! Blocking operations wait for progress. A non-blocking descriptor probes once.
//!
//! # Flush and drain
//!
//! File flush is a no-op. The `DRAIN` command waits until the transmit queue
//! and hardware FIFO are empty and the last stop bit has left the transmitter.
//! It has no timeout. `FLUSH_TX` discards queued output. If a discard stops an
//! active transfer, `DRAIN` waits for the transmitter to stop.

use core::task::{Context as TaskContext, Poll};

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use file_system::{
    BaseOperations, CharacterDevice, Context, ControlCommand, ControlCommandIdentifier,
    MountOperations, Operation, Size, is_synchronous_probe,
};
use io_error::{Kind, Result};
use peripherals::uart::{
    Config, DataBits, Error as UartError, FlowControl, Parity, StopBits, UartControl,
};
use portable_atomic::{AtomicU8, Ordering};
use shared::AnyByLayout;

use crate::device::Holders;

use device::uart::{
    ABI_VERSION, ConfigAbi, DRAIN, FLOW_CONTROL_NONE, FLOW_CONTROL_RTS_CTS, FLOW_CONTROL_XON_XOFF,
    FLUSH_RX, FLUSH_TX, GET_CONFIG, PARITY_EVEN, PARITY_NONE, PARITY_ODD, SET_CONFIG, VersionAbi,
};

const RECEIVE: u8 = 1;
const TRANSMIT: u8 = 2;

/// Stored in the `Context` of each descriptor of an opening.
struct Opening {
    /// The directions in which this descriptor waits.
    waiting: u8,
}

impl Opening {
    fn install(context: &mut Context) {
        *context = Context::new(Some(Self { waiting: 0 }));
    }
}

struct Session {
    holders: Holders,
    cancelled: AtomicU8,
}

impl Session {
    fn open(&self, context: &mut Context) -> Result<()> {
        self.holders.acquire()?;
        Opening::install(context);
        Ok(())
    }

    /// Gives a duplicate of `context` a share of its opening.
    fn duplicate(&self, context: &Context) -> Context {
        let mut duplicate = Context::new_empty();
        if context.get_private_data_of_type::<Opening>().is_some() {
            self.holders.share();
            Opening::install(&mut duplicate);
        }
        duplicate
    }

    fn close(&self, context: &mut Context) {
        if let Some(opening) = context.take_private_data_of_type::<Opening>() {
            self.cancelled.fetch_or(opening.waiting, Ordering::AcqRel);
            self.holders.release(None);
        }
    }

    fn cancel(&self, context: &mut Context, operation: Operation) {
        let direction = match operation {
            Operation::Read => RECEIVE,
            Operation::Write | Operation::Control => TRANSMIT,
            Operation::Flush => return,
        };
        if let Some(opening) = context.get_private_data_mutable_of_type::<Opening>() {
            let waiting = opening.waiting & direction;
            if waiting != 0 {
                self.cancelled.fetch_or(waiting, Ordering::AcqRel);
                opening.waiting &= !direction;
            }
        }
    }
}

struct Endpoint<U> {
    uart: U,
    waiting: u8,
}

impl<U: UartControl> Endpoint<U> {
    fn cancel(&mut self, directions: u8) {
        if directions & RECEIVE != 0 {
            self.uart.cancel_read();
        }
        if directions & TRANSMIT != 0 {
            self.uart.cancel_transmit();
        }
        self.waiting &= !directions;
    }
}

/// UART character device with one exclusive opening and one wait per direction.
/// The duplicates of a descriptor share its opening. The device is free after
/// the last of them closes.
pub struct UartHandle<U> {
    session: Session,
    endpoint: Mutex<CriticalSectionRawMutex, Endpoint<U>>,
}

impl<U: UartControl> UartHandle<U> {
    pub fn new(mut uart: U) -> Result<Self> {
        uart.set_nonblocking(true).map_err(map_error)?;
        Ok(Self {
            session: Session {
                holders: Holders::new(),
                cancelled: AtomicU8::new(0),
            },
            endpoint: Mutex::new(Endpoint { uart, waiting: 0 }),
        })
    }

    fn with_endpoint<T>(
        &self,
        task: &mut TaskContext<'_>,
        operation: impl FnOnce(&mut Endpoint<U>, &mut TaskContext<'_>) -> Poll<Result<T>>,
    ) -> Poll<Result<T>> {
        let Ok(mut endpoint) = self.endpoint.try_lock() else {
            // Retry short cross-core lock contention. Hardware waits use
            // the driver's waker and do not take this path.
            if is_synchronous_probe(task) {
                return Poll::Ready(Err(Kind::WouldBlock));
            }
            task.waker().wake_by_ref();
            return Poll::Pending;
        };
        self.clear_cancelled_waits(&mut endpoint);
        let result = operation(&mut endpoint, task);
        drop(endpoint);
        self.finish_cancellation();
        result
    }

    fn clear_cancelled_waits(&self, endpoint: &mut Endpoint<U>) {
        endpoint.cancel(self.session.cancelled.swap(0, Ordering::AcqRel));
    }

    fn finish_cancellation(&self) {
        // If a poll owns the endpoint, it checks for cancellation after it
        // releases the lock. A new poll clears cancellations before starting.
        while self.session.cancelled.load(Ordering::Acquire) != 0 {
            let Ok(mut endpoint) = self.endpoint.try_lock() else {
                return;
            };
            self.clear_cancelled_waits(&mut endpoint);
        }
    }

    fn poll_io<T>(
        &self,
        context: &mut Context,
        task: &mut TaskContext<'_>,
        direction: u8,
        operation: impl FnOnce(&mut U, &mut TaskContext<'_>) -> Poll<core::result::Result<T, UartError>>,
    ) -> Poll<Result<T>> {
        let opening = context
            .get_private_data_mutable_of_type::<Opening>()
            .ok_or(Kind::BadDescriptor)?;
        self.with_endpoint(task, |endpoint, task| {
            if endpoint.waiting & direction != 0 && opening.waiting & direction == 0 {
                return Poll::Ready(Err(occupied_direction(task)));
            }
            match operation(&mut endpoint.uart, task) {
                Poll::Ready(result) => {
                    endpoint.cancel(direction);
                    opening.waiting &= !direction;
                    Poll::Ready(result.map_err(map_error))
                }
                Poll::Pending => {
                    opening.waiting |= direction;
                    endpoint.waiting |= direction;
                    Poll::Pending
                }
            }
        })
    }
}

impl<U: UartControl + Send> BaseOperations for UartHandle<U> {
    fn open(&self, context: &mut Context) -> Result<()> {
        self.session.open(context)
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        self.session.close(context);
        self.finish_cancellation();
        Ok(())
    }

    fn clone_context(&self, context: &Context) -> Result<Context> {
        Ok(self.session.duplicate(context))
    }

    fn cancel_operation(&self, context: &mut Context, operation: Operation) {
        self.session.cancel(context, operation);
        self.finish_cancellation();
    }

    fn read(
        &self,
        context: &mut Context,
        task: &mut TaskContext<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> Poll<Result<usize>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        self.poll_io(context, task, RECEIVE, |uart, task| {
            uart.poll_read(task, buffer)
        })
    }

    fn write(
        &self,
        context: &mut Context,
        task: &mut TaskContext<'_>,
        buffer: &[u8],
        _: Size,
    ) -> Poll<Result<usize>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        self.poll_io(context, task, TRANSMIT, |uart, task| {
            uart.poll_write(task, buffer)
        })
    }

    fn control(
        &self,
        context: &mut Context,
        task: &mut TaskContext<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        if command == DRAIN::IDENTIFIER {
            check_version(DRAIN::cast_input(input)?.version)?;
            let output = DRAIN::cast_output(output)?;
            self.poll_io(context, task, TRANSMIT, UartControl::poll_drain)
                .map_ok(|()| {
                    *output = version_abi();
                })
        } else {
            self.with_endpoint(task, |endpoint, task| {
                let conflicts = (endpoint.waiting != 0 && command == SET_CONFIG::IDENTIFIER)
                    || (endpoint.waiting & RECEIVE != 0 && command == FLUSH_RX::IDENTIFIER);
                Poll::Ready(if conflicts {
                    Err(occupied_direction(task))
                } else {
                    endpoint.control(command, input, output)
                })
            })
        }
    }
}

impl<U: Send> MountOperations for UartHandle<U> {}

impl<U: UartControl + Send> CharacterDevice for UartHandle<U> {}

impl<U: UartControl> Endpoint<U> {
    fn control(
        &mut self,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Result<()> {
        if command == GET_CONFIG::IDENTIFIER {
            let request = GET_CONFIG::cast_input(input)?;
            check_version(request.version)?;
            *GET_CONFIG::cast_output(output)? = config_to_abi(self.uart.config());
        } else if command == SET_CONFIG::IDENTIFIER {
            let request = SET_CONFIG::cast_input(input)?;
            check_version(request.version)?;
            let config = config_from_abi(request)?;
            // `configure` validates against the capabilities and leaves the
            // current configuration unchanged on error.
            self.uart.configure(config).map_err(map_error)?;
            *SET_CONFIG::cast_output(output)? = version_abi();
        } else if command == FLUSH_RX::IDENTIFIER {
            check_version(FLUSH_RX::cast_input(input)?.version)?;
            self.uart.flush_rx().map_err(map_error)?;
            *FLUSH_RX::cast_output(output)? = version_abi();
        } else if command == FLUSH_TX::IDENTIFIER {
            check_version(FLUSH_TX::cast_input(input)?.version)?;
            self.uart.flush_tx().map_err(map_error)?;
            *FLUSH_TX::cast_output(output)? = version_abi();
        } else {
            return Err(Kind::Unsupported);
        }
        Ok(())
    }
}

fn occupied_direction(task: &TaskContext<'_>) -> Kind {
    if is_synchronous_probe(task) {
        Kind::WouldBlock
    } else {
        Kind::ResourceBusy
    }
}

fn version_abi() -> VersionAbi {
    VersionAbi {
        version: ABI_VERSION,
    }
}

fn check_version(version: u32) -> Result<()> {
    if version == ABI_VERSION {
        Ok(())
    } else {
        Err(Kind::InvalidArgument)
    }
}

fn config_to_abi(config: Config) -> ConfigAbi {
    ConfigAbi {
        version: ABI_VERSION,
        baud_rate: config.baud_rate,
        data_bits: match config.data_bits {
            DataBits::Five => 5,
            DataBits::Six => 6,
            DataBits::Seven => 7,
            DataBits::Eight => 8,
        },
        stop_bits: match config.stop_bits {
            StopBits::One => 1,
            StopBits::Two => 2,
        },
        parity: match config.parity {
            Parity::None => PARITY_NONE,
            Parity::Even => PARITY_EVEN,
            Parity::Odd => PARITY_ODD,
        },
        flow_control: match config.flow_control {
            FlowControl::None => FLOW_CONTROL_NONE,
            FlowControl::RtsCts => FLOW_CONTROL_RTS_CTS,
            FlowControl::XonXoff => FLOW_CONTROL_XON_XOFF,
        },
    }
}

fn config_from_abi(abi: &ConfigAbi) -> Result<Config> {
    let data_bits = match abi.data_bits {
        5 => DataBits::Five,
        6 => DataBits::Six,
        7 => DataBits::Seven,
        8 => DataBits::Eight,
        _ => return Err(Kind::InvalidArgument),
    };
    let stop_bits = match abi.stop_bits {
        1 => StopBits::One,
        2 => StopBits::Two,
        _ => return Err(Kind::InvalidArgument),
    };
    let parity = match abi.parity {
        PARITY_NONE => Parity::None,
        PARITY_EVEN => Parity::Even,
        PARITY_ODD => Parity::Odd,
        _ => return Err(Kind::InvalidArgument),
    };
    let flow_control = match abi.flow_control {
        FLOW_CONTROL_NONE => FlowControl::None,
        FLOW_CONTROL_RTS_CTS => FlowControl::RtsCts,
        FLOW_CONTROL_XON_XOFF => FlowControl::XonXoff,
        _ => return Err(Kind::InvalidArgument),
    };
    Ok(Config::new(
        abi.baud_rate,
        data_bits,
        stop_bits,
        parity,
        flow_control,
    ))
}

/// Maps a UART error to the file system error seen by applications.
fn map_error(error: UartError) -> Kind {
    match error {
        UartError::WouldBlock => Kind::WouldBlock,
        UartError::UnsupportedBaudRate
        | UartError::UnsupportedDataBits
        | UartError::UnsupportedStopBits
        | UartError::UnsupportedParity
        | UartError::UnsupportedFlowControl => Kind::Unsupported,
        UartError::Framing | UartError::ParityError | UartError::Overrun | UartError::Io => {
            Kind::InputOutput
        }
    }
}

/// Mounts `uart` at `/devices/uart/<name>`, creating `/devices` and
/// `/devices/uart` when they do not exist. `name` must be a single path
/// component such as `loop0`.
#[cfg(feature = "vfs")]
pub async fn mount_uart<U>(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    name: &str,
    uart: U,
) -> io_error::Result<()>
where
    U: UartControl + Send + 'static,
{
    use file_system::Path;

    let path = crate::mount::device_path(Path::UART_DEVICES, name)?;
    let handle = UartHandle::new(uart)?;

    crate::mount::prepare_device_directory(virtual_file_system, task, Path::UART_DEVICES).await?;

    crate::mount::mount_character_device(
        virtual_file_system,
        task,
        path.as_ref(),
        alloc::boxed::Box::new(handle),
        None,
        file_system::Permissions::DEVICE_DEFAULT,
    )
    .await
}

#[cfg(all(test, target_os = "linux"))]
#[allow(clippy::disallowed_types, reason = "The host test counts task wakeups")]
mod tests {
    extern crate std;
    use super::{BaseOperations, Context, TaskContext, UartHandle};
    use core::sync::atomic::{AtomicUsize, Ordering};
    use file_system::SynchronousOperations;
    use io_error::Kind;
    use peripherals::uart::{Capabilities, LoopbackUart};
    use std::{
        sync::Arc,
        task::{Wake, Waker},
    };

    struct WakeCount(AtomicUsize);

    impl Wake for WakeCount {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn pair() -> LoopbackUart<1> {
        LoopbackUart::<1>::new(Capabilities {
            min_baud_rate: 115_200,
            max_baud_rate: 115_200,
            data_five: false,
            data_six: false,
            data_seven: false,
            data_eight: true,
            stop_two: false,
            parity_even: false,
            parity_odd: false,
            rts_cts: false,
            xon_xoff: false,
        })
    }

    #[test]
    fn short_endpoint_contention_retries_blocking_operations() {
        let pair = pair();
        let [uart, _] = pair.endpoints();
        let node = UartHandle::new(uart).unwrap();
        let mut opening = Context::new_empty();
        node.open(&mut opening).unwrap();
        let wakes = Arc::new(WakeCount(AtomicUsize::new(0)));
        let waker = Waker::from(wakes.clone());
        let mut task = TaskContext::from_waker(&waker);

        let lock = node.endpoint.try_lock().unwrap();
        assert!(node.read(&mut opening, &mut task, &mut [0], 0).is_pending());
        assert_eq!(wakes.0.load(Ordering::Relaxed), 1);
        assert!(node.write(&mut opening, &mut task, b"x", 0).is_pending());
        assert_eq!(wakes.0.load(Ordering::Relaxed), 2);
        assert_eq!(
            node.read_sync(&mut opening, &mut [0], 0),
            Err(Kind::WouldBlock)
        );
        drop(lock);
        assert_eq!(wakes.0.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_duplicate_of_a_context_without_an_opening_holds_nothing() {
        let pair = pair();
        let [uart, _] = pair.endpoints();
        let node = UartHandle::new(uart).unwrap();
        let mut opening = Context::new_empty();
        node.open(&mut opening).unwrap();

        let mut duplicate = node.clone_context(&Context::new_empty()).unwrap();
        node.close(&mut duplicate).unwrap();
        assert_eq!(
            node.open(&mut Context::new_empty()),
            Err(Kind::ResourceBusy)
        );
        node.close(&mut opening).unwrap();
        node.open(&mut Context::new_empty()).unwrap();
    }
}
