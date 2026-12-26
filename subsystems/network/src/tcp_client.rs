//! The TCP client device.
//!
//! The Cargo feature `tcp_client_device` adds [`TcpClientDevice`], a character device
//! at [`PATH`](TcpClientDevice::PATH). Each opening is at most one plain TCP
//! connection. The module `device::tcp_client` defines the interface for
//! applications. The device has no listener and no UDP.
//!
//! # Permissions
//!
//! [`TcpClientDevice::mount`] gives the node
//! [`PERMISSIONS`](TcpClientDevice::PERMISSIONS): read and write access for the owner
//! and the group of the mounting task, none for other users. This is narrower than the
//! other network devices, because a TCP connection carries any protocol (decision
//! record 0399).
//!
//! # Memory
//!
//! An opening allocates its connection state. `CONNECT` starts a task that resolves
//! the name and connects, then ends. A connection holds two socket buffers of 1 KiB.
//! No buffer exists between the application and the socket. After the last close the
//! stack keeps the socket until the server closes its side, for at most 15 seconds.
//! The device does not limit the number of openings.
//!
//! # Readiness
//!
//! `read`, `write` and `CONNECT` register their waker when they are pending. A
//! readiness probe looks at the connection of its opening:
//!
//! - Before `CONNECT` and after a failure, `read` and `write` return an error at
//!   once, so both directions are ready. A failure also reports `ERROR` and
//!   `HANGUP`.
//! - During the connection attempt, no direction is ready.
//! - A connection is ready to read when data waits or when the server closed its
//!   side, and ready to write when the socket buffer has room. The end of both
//!   sides reports `HANGUP`.
//!
//! The stack runner notifies the readiness hub after a poll that changed a
//! socket, and the connection task notifies it at the end of the attempt.

use alloc::boxed::Box;
use core::{
    cell::RefCell,
    future::Future,
    pin::pin,
    task::{Context as TaskContext, Poll},
    time::Duration,
};

use device::tcp_client::{ABI_VERSION, CONNECT, CONNECT_TLS, ConnectParameters};
use embassy_futures::{
    block_on,
    select::{Either, select},
};
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    signal::Signal,
    waitqueue::WakerRegistration,
};
use file_system::{
    BaseOperations, CharacterDevice, Context, ControlCommand, ControlCommandIdentifier,
    MountOperations, Path, Permission, Permissions, ReadyEvents, Size, Special,
    readiness::notify_readiness,
};
use io_error::{Kind, Result};
use portable_atomic::{AtomicUsize, Ordering};
use portable_atomic_util::Arc;
use shared::AnyByLayout;
use virtual_file_system::{ItemStatic, VirtualFileSystem};

use crate::{Manager, TcpSocket, stream::Stream};

enum Connection {
    Idle,
    Connecting,
    Connected(TcpSocket),
    /// The connection failed, or the application closed the device.
    Failed(Kind),
}

struct State {
    connection: Connection,
    /// The task that waits for the end of the connection attempt.
    waker: WakerRegistration,
}

/// The state that the openings of one connection share with the connection task.
struct Shared {
    state: Mutex<CriticalSectionRawMutex, RefCell<State>>,
    /// Signaled when the application closes the device.
    cancelled: Signal<CriticalSectionRawMutex, ()>,
    openings: AtomicUsize,
}

impl Shared {
    fn with_state<R>(&self, operation: impl FnOnce(&mut State) -> R) -> R {
        self.state.lock(|state| operation(&mut state.borrow_mut()))
    }

    /// Run `operation` on the socket of an open connection.
    fn poll_socket<R>(
        &self,
        cx: &mut TaskContext<'_>,
        operation: impl FnOnce(&mut TcpSocket, &mut TaskContext<'_>) -> Poll<Result<R>>,
    ) -> Poll<Result<R>> {
        self.with_state(|state| match &mut state.connection {
            Connection::Idle => Poll::Ready(Err(Kind::NotConnected)),
            Connection::Connecting => {
                state.waker.register(cx.waker());
                Poll::Pending
            }
            Connection::Connected(socket) => operation(socket, cx),
            Connection::Failed(error) => Poll::Ready(Err(*error)),
        })
    }
}

/// Close the connection. The stack sends the queued bytes, then frees the buffers.
fn close_socket(mut socket: TcpSocket) {
    block_on(socket.close());
}

/// A character device. Each opening is at most one TCP connection. See the
/// [module documentation](self).
#[derive(Clone, Copy)]
pub struct TcpClientDevice {
    manager: &'static Manager,
    task_manager: &'static task::Manager,
}

impl TcpClientDevice {
    pub const PATH: &'static Path = Path::from_str("/devices/network/tcp_client");

    /// Read and write access for the owner (root) and the group
    /// [`users::GroupIdentifier::NETWORK_CLIENTS`] only.
    pub const PERMISSIONS: Permissions = Permissions::new(
        Permission::READ_WRITE,
        Permission::READ_WRITE,
        Permission::empty(),
        Special::NONE,
    );

    pub const fn new(manager: &'static Manager, task_manager: &'static task::Manager) -> Self {
        Self {
            manager,
            task_manager,
        }
    }

    /// Mount the device at [`PATH`](Self::PATH) with [`PERMISSIONS`](Self::PERMISSIONS).
    /// The parent directory must exist, which is the case after an interface is mounted.
    pub async fn mount(
        self,
        virtual_file_system: &VirtualFileSystem,
        task: task::TaskIdentifier,
    ) -> Result<()> {
        virtual_file_system
            .mount_static_with_access(
                task,
                Self::PATH,
                ItemStatic::CharacterDevice(Box::leak(Box::new(self))),
                Some(users::GroupIdentifier::NETWORK_CLIENTS),
                Self::PERMISSIONS,
            )
            .await
    }

    fn shared(context: &Context) -> Result<&Shared> {
        context
            .get_shared_data_of_type::<Shared>()
            .ok_or(Kind::InvalidState)
    }

    /// Return the state for the task of the opening.
    fn owned(context: &Context) -> Result<Arc<Shared>> {
        context
            .share()
            .take_shared_data_of_type()
            .ok_or(Kind::InvalidState)
    }

    /// Check the parameters and start the connection task.
    fn connect(&self, worker: Arc<Shared>, parameters: ConnectParameters) -> Result<()> {
        if parameters.version != ABI_VERSION || parameters.reserved != 0 {
            return Err(Kind::InvalidArgument);
        }
        if parameters.flags != 0 {
            return Err(if parameters.flags == CONNECT_TLS {
                Kind::Unsupported
            } else {
                Kind::InvalidArgument
            });
        }
        let length = usize::from(parameters.host_length);
        let host = parameters.host.get(..length).ok_or(Kind::InvalidArgument)?;
        if length == 0
            || core::str::from_utf8(host).is_err()
            || parameters.port == 0
            || parameters.timeout_milliseconds == 0
        {
            return Err(Kind::InvalidArgument);
        }

        let manager = self.manager;
        let spawned = self.task_manager.spawn_send(
            task::Manager::ROOT_TASK_IDENTIFIER,
            "TCP connection",
            None,
            move |_| async move { run_connection(manager, &worker, parameters).await },
        );
        if spawned.is_err() {
            return Err(Kind::ResourceBusy);
        }
        Ok(())
    }
}

/// Resolve the host and connect, within the time limit, unless the application closes
/// the device first.
async fn run_connection(manager: &'static Manager, shared: &Shared, parameters: ConnectParameters) {
    let length = usize::from(parameters.host_length);
    // `connect` checked the length and the encoding.
    let host = core::str::from_utf8(&parameters.host[..length]).unwrap_or_default();
    let attempt = embassy_time::with_timeout(
        embassy_time::Duration::try_from(Duration::from_millis(
            parameters.timeout_milliseconds.into(),
        ))
        .unwrap_or(embassy_time::Duration::MAX),
        Stream::connect_tcp(manager, host, parameters.port),
    );
    let Either::First(result) = select(attempt, shared.cancelled.wait()).await else {
        return;
    };
    let unused = shared.with_state(|state| {
        let result = match result.unwrap_or(Err(Kind::TimedOut)) {
            Ok(Stream::Tcp(socket)) => Ok(socket),
            // The device does not ask for TLS yet.
            #[cfg(all(feature = "mqtt", feature = "transport_layer_security"))]
            Ok(Stream::Tls(_)) => Err(Kind::Unsupported),
            Err(error) => Err(error),
        };
        // The application can close the device before this task runs again.
        if !matches!(state.connection, Connection::Connecting) {
            return result.ok();
        }
        state.connection = match result {
            Ok(socket) => Connection::Connected(socket),
            Err(error) => Connection::Failed(error),
        };
        state.waker.wake();
        None
    });
    notify_readiness();
    if let Some(socket) = unused {
        close_socket(socket);
    }
}

impl BaseOperations for TcpClientDevice {
    fn open(&self, context: &mut Context) -> Result<()> {
        *context = Context::new_shared(Shared {
            state: Mutex::new(RefCell::new(State {
                connection: Connection::Idle,
                waker: WakerRegistration::new(),
            })),
            cancelled: Signal::new(),
            openings: AtomicUsize::new(1),
        });
        Ok(())
    }

    fn close(&self, context: &mut Context) -> Result<()> {
        if let Some(shared) = context.take_shared_data_of_type::<Shared>()
            && shared.openings.fetch_sub(1, Ordering::AcqRel) == 1
        {
            let connection = shared.with_state(|state| {
                core::mem::replace(&mut state.connection, Connection::Failed(Kind::Interrupted))
            });
            shared.cancelled.signal(());
            // Outside the critical section: closing locks the stack.
            if let Connection::Connected(socket) = connection {
                close_socket(socket);
            }
            // A probe can outlive the opening.
            notify_readiness();
        }
        Ok(())
    }

    fn read(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> Poll<Result<usize>> {
        // One poll of `read` is one attempt. The socket keeps the waker.
        Self::shared(context)?.poll_socket(cx, |socket, cx| pin!(socket.read(buffer)).poll(cx))
    }

    fn write(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        buffer: &[u8],
        _: Size,
    ) -> Poll<Result<usize>> {
        Self::shared(context)?.poll_socket(cx, |socket, cx| pin!(socket.write(buffer)).poll(cx))
    }

    fn control(
        &self,
        context: &mut Context,
        cx: &mut TaskContext<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        _: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        if command != CONNECT::IDENTIFIER {
            return Poll::Ready(Err(Kind::Unsupported));
        }
        let shared = Self::shared(context)?;
        // One critical section claims the opening: two calls cannot start two connections.
        let claimed = shared.with_state(|state| {
            let idle = matches!(state.connection, Connection::Idle);
            if idle {
                state.connection = Connection::Connecting;
            }
            idle
        });
        if claimed
            && let Err(error) = CONNECT::cast_input(input)
                .and_then(|parameters| self.connect(Self::owned(context)?, *parameters))
        {
            shared.with_state(|state| {
                state.connection = Connection::Idle;
                state.waker.wake();
            });
            notify_readiness();
            return Poll::Ready(Err(error));
        }
        shared.poll_socket(cx, |_, _| Poll::Ready(Ok(())))
    }

    fn clone_context(&self, context: &Context) -> Result<Context> {
        let shared = Self::shared(context)?;
        shared.openings.fetch_add(1, Ordering::AcqRel);
        Ok(context.share())
    }
}

impl MountOperations for TcpClientDevice {}
impl CharacterDevice for TcpClientDevice {
    fn readiness(&self, context: &Context, interests: ReadyEvents) -> Result<Option<ReadyEvents>> {
        let events = Self::shared(context)?.with_state(|state| match &state.connection {
            Connection::Idle => Some(interests),
            Connection::Connecting => Some(ReadyEvents::empty()),
            Connection::Failed(_) => Some(interests | ReadyEvents::ERROR | ReadyEvents::HANGUP),
            Connection::Connected(socket) => socket.try_with(|socket| {
                let mut events = ReadyEvents::empty();
                // An operation on a direction that ended returns at once.
                events.set(ReadyEvents::READ, socket.can_recv() || !socket.may_recv());
                events.set(ReadyEvents::WRITE, socket.can_send() || !socket.may_send());
                events &= interests;
                events.set(ReadyEvents::HANGUP, !socket.is_active());
                events
            }),
        });
        Ok(Some(events.unwrap_or_else(|| {
            // Another task holds the stack for a short time: let the waiters probe again.
            notify_readiness();
            ReadyEvents::empty()
        })))
    }
}

#[cfg(test)]
mod tests;
