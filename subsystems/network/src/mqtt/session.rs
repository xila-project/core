//! The worker task of one MQTT session.

use alloc::vec::Vec;
use core::{cell::RefCell, pin::pin, time::Duration};

use device::mqtt::{NO_IDENTIFIER, PROTOCOL_5};
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    channel::Channel,
    signal::Signal,
};
use file_system::readiness::notify_readiness;
use io_error::{Kind, Result};
use minimq::{
    Buffers, ConfigBuilder, ConnectEvent, Connection, Error, InboundPublish, Io, Op, Protocol,
    PubError, Publication, QoS, ResourceError, Session, SubscriptionOptions, TopicFilter,
};
use portable_atomic::{AtomicBool, AtomicUsize, Ordering};
use zeroize::Zeroizing;

use super::{
    Configuration,
    frame::{self, Command, Connect},
};
use crate::{Manager, stream::Stream};

/// The number of commands that wait for the worker. Each one holds a heap buffer.
pub(super) const COMMAND_QUEUE_LENGTH: usize = 1;
/// The number of events that wait for the application. Each one holds a heap buffer.
pub(super) const EVENT_QUEUE_LENGTH: usize = 1;
/// The number of packets that wait for an acknowledgement. The client library has the same
/// limit, but does not export it.
const MAXIMUM_PENDING: usize = 8;
/// The time limit for name resolution, the connection, the TLS handshake and the MQTT
/// handshake together.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The time limit for the commands that remain when the application closes the device, and
/// for the final `DISCONNECT` packet.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// The identifiers of the commands that wait for an acknowledgement of the broker.
type Pending = [Option<(u16, Op)>; MAXIMUM_PENDING];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    /// No `CONNECT` command was accepted.
    Idle,
    /// The worker runs.
    Running,
    /// The worker has finished. The event queue holds the last events.
    Finished,
}

/// An event frame that the application reads.
pub(super) enum Event {
    Frame(Vec<u8>),
    /// The last event. It needs no allocation, so it exists even when memory is exhausted.
    Disconnected([u8; frame::DISCONNECTED_SIZE]),
}

impl Event {
    pub(super) fn bytes(&self) -> &[u8] {
        match self {
            Self::Frame(frame) => frame,
            Self::Disconnected(frame) => frame,
        }
    }
}

pub(super) struct State {
    pub phase: Phase,
    /// The largest frame of a command that waits for an acknowledgement.
    pub room: u16,
    /// The broker can resume the session. It then keeps the packet identifiers of unfinished
    /// QoS 2 publications, but the client library starts at 1 again. The broker can take a new
    /// message for an old one, discard it and acknowledge it, so the device refuses QoS 2.
    pub can_resume: bool,
    /// The event frame that the application reads, and the number of bytes read.
    pub partial: Option<(Event, usize)>,
    /// The last event of a finished session. The reader takes it when the event queue is empty.
    /// The stream ends after it.
    pub disconnected: Option<[u8; frame::DISCONNECTED_SIZE]>,
}

/// The state that one opening of the device shares with its worker.
pub(super) struct Shared {
    pub commands: Channel<CriticalSectionRawMutex, Vec<u8>, COMMAND_QUEUE_LENGTH>,
    pub events: Channel<CriticalSectionRawMutex, Vec<u8>, EVENT_QUEUE_LENGTH>,
    /// Signaled when the application closes the device. A signal wakes one wait only.
    cancelled: Signal<CriticalSectionRawMutex, ()>,
    closed: AtomicBool,
    pub state: Mutex<CriticalSectionRawMutex, RefCell<State>>,
    /// The number of openings of the device that share the session.
    pub openings: AtomicUsize,
}

impl Shared {
    pub(super) fn new() -> Self {
        Self {
            commands: Channel::new(),
            events: Channel::new(),
            cancelled: Signal::new(),
            closed: AtomicBool::new(false),
            state: Mutex::new(RefCell::new(State {
                phase: Phase::Idle,
                room: 0,
                can_resume: false,
                partial: None,
                disconnected: None,
            })),
            openings: AtomicUsize::new(1),
        }
    }

    /// Tell the worker that the application closed the device. The worker still sends the
    /// commands that the device accepted.
    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.cancelled.signal(());
        self.events.clear();
    }

    /// Wait until the application closes the device.
    async fn wait_closed(&self) {
        if !self.closed.load(Ordering::Acquire) {
            self.cancelled.wait().await;
        }
    }

    pub(super) fn with_state<R>(&self, operation: impl FnOnce(&mut State) -> R) -> R {
        self.state.lock(|state| operation(&mut state.borrow_mut()))
    }
}

/// Where the worker gets a TLS connection from.
#[cfg(feature = "transport_layer_security")]
pub(super) type Tls = Option<&'static crate::tls::Service>;
#[cfg(not(feature = "transport_layer_security"))]
pub(super) type Tls = ();

fn buffer(length: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| Kind::OutOfMemory)?;
    bytes.resize(length, 0);
    Ok(bytes)
}

fn error_kind(error: Error<Kind>) -> Kind {
    match error {
        Error::Transport(kind) => kind,
        Error::Disconnected => Kind::ConnectionReset,
        Error::WriteZero => Kind::BrokenPipe,
        Error::NotReady => Kind::ResourceBusy,
        Error::InvalidRequest => Kind::InvalidArgument,
        Error::Peer(_) => Kind::ProtocolError,
        Error::Resource(ResourceError::InflightExhausted) => Kind::ResourceBusy,
        Error::Resource(_) => Kind::MessageTooLarge,
        _ => Kind::InputOutput,
    }
}

fn quality_of_service(value: u8) -> QoS {
    match value {
        0 => QoS::AtMostOnce,
        1 => QoS::AtLeastOnce,
        _ => QoS::ExactlyOnce,
    }
}

fn message_frame(message: &InboundPublish<'_>) -> Result<Vec<u8>> {
    frame::message(
        message.qos() as u8,
        message.retained(),
        message.topic(),
        message.payload(),
    )
}

/// Run one session and report its end to the application.
pub(super) async fn run(
    manager: &'static Manager,
    tls: Tls,
    shared: &Shared,
    configuration: Configuration,
    connect_frame: Zeroizing<Vec<u8>>,
) {
    let result = execute(manager, tls, shared, configuration, connect_frame).await;
    // After the application closed the device, nobody reads the last event.
    let closed = shared.closed.load(Ordering::Acquire);
    shared.with_state(|state| {
        state.phase = Phase::Finished;
        if !closed {
            state.disconnected = Some(frame::disconnected(result.err()));
        }
    });
    // Release a writer that waits for room in the command queue.
    shared.commands.clear();
    notify_readiness();
    // Wake a reader that waits. The reader takes the last event from the state, so the end of the
    // session needs no allocation. When the queue is full, no reader waits.
    let _ = shared.events.try_send(Vec::new());
}

#[cfg_attr(
    not(feature = "transport_layer_security"),
    expect(unused_variables, reason = "TLS is not built")
)]
async fn open_stream(manager: &'static Manager, tls: Tls, connect: &Connect<'_>) -> Result<Stream> {
    if !connect.tls {
        return Stream::connect_tcp(manager, connect.host, connect.port).await;
    }
    #[cfg(feature = "transport_layer_security")]
    if let Some(service) = tls {
        return Stream::connect_tls(service, connect.host, connect.port, CONNECT_TIMEOUT).await;
    }
    Err(Kind::Unsupported)
}

async fn execute(
    manager: &'static Manager,
    tls: Tls,
    shared: &Shared,
    configuration: Configuration,
    connect_frame: Zeroizing<Vec<u8>>,
) -> Result<()> {
    let Command::Connect(connect) = Command::parse(&connect_frame)? else {
        return Err(Kind::InvalidState);
    };
    let mut receive = buffer(usize::from(configuration.receive_buffer_size))?;
    // The client encodes the connect packet, with the password, into the transmit buffer.
    let mut transmit = Zeroizing::new(buffer(usize::from(configuration.transmit_buffer_size))?);
    // The client keeps the credentials and the will payload for the whole session. Copy only
    // them, so that the rest of the frame is freed after the connection opens.
    #[cfg(feature = "mqtt_last_will")]
    let will_payload = connect.will.as_ref().map_or(&[][..], |will| will.payload);
    #[cfg(not(feature = "mqtt_last_will"))]
    let will_payload: &[u8] = &[];
    let kept = [connect.user_name.as_bytes(), connect.password, will_payload];
    let mut secrets = Zeroizing::new(Vec::new());
    secrets
        .try_reserve_exact(kept.iter().map(|part| part.len()).sum())
        .map_err(|_| Kind::OutOfMemory)?;
    for part in kept {
        secrets.extend_from_slice(part);
    }
    let (user_name, rest) = secrets.split_at(connect.user_name.len());
    let (password, will_payload) = rest.split_at(connect.password.len());
    let protocol = if connect.version == PROTOCOL_5 {
        Protocol::V5
    } else {
        Protocol::V3_1_1 {
            clean_session: connect.clean_session,
        }
    };
    let mut builder = ConfigBuilder::new(Buffers::new(&mut receive, &mut transmit[..]))
        .client_id(connect.client_identifier)
        .map_err(|_| Kind::InvalidArgument)?
        .keepalive_interval(connect.keep_alive)
        .protocol(protocol);
    if !user_name.is_empty() {
        builder = builder
            .auth(
                core::str::from_utf8(user_name).map_err(|_| Kind::InvalidArgument)?,
                password,
            )
            .map_err(|_| Kind::InvalidArgument)?;
    }
    #[cfg(feature = "mqtt_last_will")]
    if let Some(will) = &connect.will {
        let mut message = minimq::Will::new(will.topic, will_payload, &[])
            .map_err(|_| Kind::InvalidArgument)?
            .qos(quality_of_service(will.quality));
        if will.retain {
            message = message.retained();
        }
        builder = builder.will(message).map_err(|_| Kind::InvalidArgument)?;
    }
    #[cfg(feature = "mqtt_last_will")]
    let has_will = connect.will.is_some();
    #[cfg(not(feature = "mqtt_last_will"))]
    let (has_will, _) = (false, will_payload);
    let mut session = Session::new(builder);

    // One time limit covers name resolution, the connection, the TLS handshake and the MQTT
    // handshake.
    let deadline =
        embassy_time::Instant::now() + embassy_time::Duration::try_from(CONNECT_TIMEOUT).unwrap();
    let mut stream = embassy_time::with_deadline(deadline, open_stream(manager, tls, &connect))
        .await
        .map_err(|_| Kind::TimedOut)??;
    // The client library borrows the stream, so that each end of the session reaches the close.
    let connected = embassy_time::with_deadline(deadline, async {
        // The client library sends no ping while the application publishes often, and
        // waits without a limit for an acknowledgement. The socket finds a lost network.
        stream.set_keep_alive(connect.keep_alive).await;
        session.connect(&mut stream).await.map_err(error_kind)
    })
    .await
    .unwrap_or(Err(Kind::TimedOut));
    // A block, and not a future of its own, which would make the session task larger. Each
    // failure leaves the block and reaches the close.
    let result = 'session: {
        let mut connection = match connected {
            Ok(connection) => connection,
            Err(error) => break 'session Err(error),
        };
        drop(connect_frame);

        let resumed = connection.connect_event() == ConnectEvent::Reconnected;
        match frame::connected(resumed) {
            Ok(event) => send_event(shared, event).await,
            Err(error) => break 'session Err(error),
        }

        let requested = match serve(shared, &mut connection).await {
            Ok(requested) => requested,
            Err(error) => break 'session Err(error),
        };
        // The broker discards the will when it receives the `DISCONNECT` packet. It publishes
        // the will when the connection closes without this packet.
        if requested || !has_will {
            // Best effort: the broker also detects a closed connection.
            let _ = embassy_time::with_timeout(
                embassy_time::Duration::try_from(CLOSE_TIMEOUT).unwrap(),
                connection.disconnect(),
            )
            .await;
        }
        Ok(())
    };
    // `Interrupted` means that a command did not finish in time after the close of the device.
    // The connection still works, and the close sends the bytes that wait in the socket.
    stream
        .end(
            matches!(result, Ok(()) | Err(Kind::Interrupted)),
            embassy_time::Duration::try_from(CLOSE_TIMEOUT).unwrap(),
        )
        .await;
    result
}

/// Queue an event for the application. Drop it when the application closed the device.
async fn send_event(shared: &Shared, event: Vec<u8>) {
    if !shared.closed.load(Ordering::Acquire) {
        let _ = select(shared.events.send(event), shared.wait_closed()).await;
        notify_readiness();
    }
}

/// Drive the session until the application disconnects or closes the device, or a failure occurs.
/// Return whether the application wrote `DISCONNECT`.
///
/// A command comes before the incoming packets, so that a broker that never pauses does not
/// delay the commands. After the application closes the device, the commands that the device
/// accepted still run. The command that runs and the commands that wait each have
/// [`CLOSE_TIMEOUT`].
pub(super) async fn serve(
    shared: &Shared,
    connection: &mut Connection<'_, '_, impl Io<Error = Kind>>,
) -> Result<bool> {
    let mut pending = Pending::default();
    loop {
        // A command can interrupt `poll` after it processed an acknowledgement.
        report_completed(shared, connection, &mut pending).await?;
        let progress = async {
            match connection.poll().await {
                Ok(Some(message)) => message_frame(&message).map(Some),
                Ok(None) => Ok(None),
                Err(error) => Err(error_kind(error)),
            }
        };
        let command = async {
            let command = shared.commands.receive().await;
            // The queue has room again.
            notify_readiness();
            command
        };
        match select3(command, shared.wait_closed(), progress).await {
            Either3::First(command) => match Command::parse(&command)? {
                Command::Disconnect => return Ok(true),
                command => {
                    let closed = {
                        let mut work =
                            pin!(execute_command(shared, connection, &mut pending, command));
                        match select(&mut work, shared.wait_closed()).await {
                            Either::First(result) => {
                                result?;
                                false
                            }
                            Either::Second(()) => {
                                // Let the command finish.
                                embassy_time::with_timeout(
                                    embassy_time::Duration::try_from(CLOSE_TIMEOUT).unwrap(),
                                    work,
                                )
                                .await
                                .map_err(|_| Kind::Interrupted)??;
                                true
                            }
                        }
                    };
                    if closed {
                        return flush_commands(shared, connection, &mut pending).await;
                    }
                }
            },
            Either3::Second(()) => {
                return flush_commands(shared, connection, &mut pending).await;
            }
            Either3::Third(progress) => {
                if let Some(event) = progress? {
                    send_event(shared, event).await;
                }
            }
        }
    }
}

/// Run the commands that wait in the queue after the application closed the device. Return
/// whether one of them is `DISCONNECT`.
async fn flush_commands(
    shared: &Shared,
    connection: &mut Connection<'_, '_, impl Io<Error = Kind>>,
    pending: &mut Pending,
) -> Result<bool> {
    let commands = async {
        while let Ok(frame) = shared.commands.try_receive() {
            match Command::parse(&frame)? {
                Command::Disconnect => return Ok(true),
                command => execute_command(shared, connection, pending, command).await?,
            }
        }
        Ok(false)
    };
    embassy_time::with_timeout(
        embassy_time::Duration::try_from(CLOSE_TIMEOUT).unwrap(),
        commands,
    )
    .await
    .map_err(|_| Kind::Interrupted)?
}

/// Send the result of each command that the broker acknowledged.
///
/// An acknowledgement that refuses a command also completes it in the client library, which
/// then returns an error without the name of the command. Thus the session ends without a call
/// of this function after an error.
async fn report_completed(
    shared: &Shared,
    connection: &Connection<'_, '_, impl Io<Error = Kind>>,
    pending: &mut Pending,
) -> Result<()> {
    for slot in pending {
        if let Some((identifier, _)) =
            slot.take_if(|(_, operation)| connection.is_complete(operation))
        {
            send_event(shared, frame::completed(identifier)?).await;
        }
    }
    Ok(())
}

/// Wait for the session to make progress. Forward the message and the results that arrive
/// meanwhile.
async fn forward_progress(
    shared: &Shared,
    connection: &mut Connection<'_, '_, impl Io<Error = Kind>>,
    pending: &mut Pending,
) -> Result<()> {
    let event = match connection.poll().await {
        Ok(Some(message)) => Some(message_frame(&message)?),
        Ok(None) => None,
        Err(error) => return Err(error_kind(error)),
    };
    if let Some(event) = event {
        send_event(shared, event).await;
    }
    report_completed(shared, connection, pending).await
}

/// Whether the client refused a request because it has no room for it now. An
/// acknowledgement from the broker can free the room.
fn is_full(error: &Error<Kind>) -> bool {
    matches!(
        error,
        Error::NotReady
            | Error::Resource(ResourceError::InflightExhausted | ResourceError::BufferTooSmall)
    )
}

/// Send one command. Return its identifier and, if the broker acknowledges it, its operation.
async fn attempt(
    connection: &mut Connection<'_, '_, impl Io<Error = Kind>>,
    command: &Command<'_>,
) -> core::result::Result<(u16, Option<Op>), Error<Kind>> {
    match *command {
        Command::Subscribe {
            identifier,
            quality,
            filter,
        } => {
            let options = SubscriptionOptions::default().maximum_qos(quality_of_service(quality));
            connection
                .subscribe(&[TopicFilter::new(filter).options(options)], &[])
                .await
                .map(|operation| (identifier, Some(operation)))
        }
        Command::Unsubscribe { identifier, filter } => connection
            .unsubscribe(&[filter], &[])
            .await
            .map(|operation| (identifier, Some(operation))),
        Command::Publish {
            identifier,
            quality,
            retain,
            topic,
            payload,
        } => {
            let mut publication =
                Publication::bytes(topic, payload).qos(quality_of_service(quality));
            if retain {
                publication = publication.retain();
            }
            connection
                .publish(publication)
                .await
                .map(|operation| (identifier, operation))
                .map_err(|error| match error {
                    PubError::Session(error) => error,
                    // A byte payload fails only when the buffer has too little room for it.
                    PubError::Payload(()) => Error::Resource(ResourceError::BufferTooSmall),
                })
        }
        Command::Connect(_) | Command::Disconnect => Err(Error::InvalidRequest),
    }
}

/// Run one command. While the client has no room for it (publications that wait for an
/// acknowledgement fill the buffer or the slots), wait for the broker and retry. A command that
/// does not fit when nothing waits for an acknowledgement ends the session.
async fn execute_command(
    shared: &Shared,
    connection: &mut Connection<'_, '_, impl Io<Error = Kind>>,
    pending: &mut Pending,
    command: Command<'_>,
) -> Result<()> {
    let (identifier, operation) = loop {
        match attempt(connection, &command).await {
            Err(error) if is_full(&error) && !connection.session().is_publish_quiescent() => {
                forward_progress(shared, connection, pending).await?;
            }
            result => break result.map_err(error_kind)?,
        }
    };
    if identifier == NO_IDENTIFIER {
        return Ok(());
    }
    let Some(operation) = operation else {
        // The broker does not acknowledge a QoS 0 publication.
        send_event(shared, frame::completed(identifier)?).await;
        return Ok(());
    };
    // Each other entry waits for the broker after this call, so one is free.
    report_completed(shared, connection, pending).await?;
    let slot = pending.iter_mut().find(|slot| slot.is_none());
    *slot.ok_or(Kind::InvalidState)? = Some((identifier, operation));
    Ok(())
}
