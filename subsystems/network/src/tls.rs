//! Bounded TLS 1.3 client connections owned by the network service.

// Rustls exposes the standard Arc in its provider and connection interfaces.
#![allow(clippy::disallowed_types)]

use alloc::{sync::Arc, vec::Vec};
use core::{cell::Cell, num::NonZeroUsize, time::Duration};
use ed25519_dalek::VerifyingKey;
use embassy_sync::{
    blocking_mutex::{Mutex, raw::CriticalSectionRawMutex},
    semaphore::{FairSemaphore, Semaphore, SemaphoreReleaser},
};
use io_error::{Kind, Result};
#[cfg(feature = "transport_layer_security_recovery")]
pub use rustls::pki_types::TrustAnchor as RecoveryAnchor;
use rustls::{
    pki_types::{ServerName, UnixTime},
    time_provider::TimeProvider,
};

use crate::{DnsQueryKind, Manager, TcpSocket};

mod anchors;
mod certificate;
mod crypto;
mod handshake;
mod minimum_time;
mod signatures;
mod transport;

#[cfg(test)]
pub(crate) mod tests;

const RECEIVE_CAPACITY: usize = 16_384 + 256 + 5;
const TRANSMIT_CAPACITY: usize = 3072;
const MAXIMUM_PLAINTEXT_WRITE: usize = 2048;
const SOCKET_CAPACITY: usize = 4096;
/// Time limit of [`Connection::close`].
const CLOSE_TIMEOUT: embassy_time::Duration = embassy_time::Duration::from_secs(2);
type Slots = FairSemaphore<CriticalSectionRawMutex, 8>;
pub(crate) type ConnectionSlot = SemaphoreReleaser<'static, Slots>;

/// Policy configured by the platform during boot.
pub struct TrustPolicy {
    key: VerifyingKey,
    minimum_unix_time: Option<u64>,
    #[cfg(feature = "transport_layer_security_recovery")]
    recovery: &'static [RecoveryAnchor<'static>],
}

impl TrustPolicy {
    /// Use the named Ed25519 trust store publisher key. Supply the firmware
    /// build time in Unix seconds when it is available.
    pub fn new(publisher_key: [u8; 32], minimum_unix_time: Option<u64>) -> Result<Self> {
        let key = VerifyingKey::from_bytes(&publisher_key).map_err(|_| Kind::InvalidArgument)?;
        if key.is_weak() {
            return Err(Kind::InvalidArgument);
        }
        Ok(Self {
            key,
            minimum_unix_time,
            #[cfg(feature = "transport_layer_security_recovery")]
            recovery: &[],
        })
    }

    /// Use the compiled recovery anchors only while the store is absent.
    #[cfg(feature = "transport_layer_security_recovery")]
    pub fn with_recovery(mut self, anchors: &'static [RecoveryAnchor<'static>]) -> Self {
        self.recovery = anchors;
        self
    }
}

struct Clock<'a> {
    manager: &'a time::Manager<'a>,
    minimum_unix_time: u64,
    /// The latest start of the validity period of a verified certificate.
    verified_unix_time: Mutex<CriticalSectionRawMutex, Cell<u64>>,
}

impl<'a> Clock<'a> {
    fn new(manager: &'a time::Manager<'a>, minimum_unix_time: Option<u64>) -> Self {
        Self {
            manager,
            minimum_unix_time: minimum_unix_time.unwrap_or(0),
            verified_unix_time: Mutex::new(Cell::new(0)),
        }
    }

    /// Refuse each time before `seconds`, which must come from a verified
    /// certificate.
    fn raise(&self, seconds: u64) {
        self.verified_unix_time
            .lock(|limit| limit.set(limit.get().max(seconds)));
    }
}

impl core::fmt::Debug for Clock<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("Xila system clock")
    }
}

impl TimeProvider for Clock<'_> {
    fn current_time(&self) -> Option<UnixTime> {
        // SNTP supplies unauthenticated time, so an accepted time is not a limit
        // for the next one: one false time in the future would stop TLS. The
        // limit comes only from verified certificates (record 0448).
        let status = self.manager.status();
        if status.synchronization()?.source != time::ClockSource::Network {
            return None;
        }
        let seconds = status.seconds_at(self.manager.monotonic_now()).ok()?;
        let seconds = u64::try_from(seconds).ok()?;
        let limit = self.verified_unix_time.lock(Cell::get);
        if seconds < limit {
            log::warning!(
                "TLS: the network time {seconds} is before the limit {limit} from verified certificates, see {}",
                minimum_time::PATH
            );
            return None;
        }
        (seconds >= self.minimum_unix_time)
            .then(|| UnixTime::since_unix_epoch(Duration::from_secs(seconds)))
    }
}

/// The network manager's shared TLS client and connection slot pool.
pub struct Service {
    manager: &'static Manager,
    policy: TrustPolicy,
    clock: Arc<Clock<'static>>,
    minimum_time: minimum_time::MinimumTime,
    slots: Slots,
}

impl Service {
    pub(crate) fn new(
        manager: &'static Manager,
        clock: &'static time::Manager<'static>,
        policy: TrustPolicy,
        slots: NonZeroUsize,
    ) -> Result<Self> {
        crypto::register_random_device(manager.random_device)?;
        Ok(Self {
            manager,
            clock: Arc::new(Clock::new(clock, policy.minimum_unix_time)),
            policy,
            minimum_time: minimum_time::MinimumTime::new(),
            slots: Slots::new(slots.get()),
        })
    }

    /// Resolve the peer and return an authenticated connection. Wait for a slot
    /// before allocating socket or TLS buffers. Each socket keeps its slot
    /// until the stack reclaims its buffers, including after drop or cancellation.
    ///
    /// A failure, the time limit and a cancelled call abort the socket. The stack
    /// reclaims it when the reset left, at most 15 seconds later.
    pub async fn connect(
        &'static self,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<Connection> {
        let name = ServerName::try_from(host)
            .map_err(|_| Kind::InvalidArgument)?
            .to_owned();
        embassy_time::with_timeout(
            embassy_time::Duration::from_millis(
                u64::try_from(timeout.as_millis()).map_err(|_| Kind::InvalidArgument)?,
            ),
            async {
                let mut slot = self.acquire_slot().await?;
                let mut addresses = self
                    .manager
                    .resolve(host, DnsQueryKind::A | DnsQueryKind::Aaaa, true, None)
                    .await
                    .map_err(|error| error.kind())?
                    .into_iter();
                let mut address = addresses.next().ok_or(Kind::HostUnreachable)?;
                loop {
                    let mut socket = self
                        .manager
                        .new_tcp_socket(SOCKET_CAPACITY, SOCKET_CAPACITY, None)
                        .await?;
                    socket.retain_tls_slot(slot);
                    // A failure, the time limit and a cancelled call drop the socket.
                    socket.abort_on_drop(true);
                    let error = match socket.connect(address, port).await {
                        Ok(()) => {
                            let mut session = self.open(Socket(socket), name).await?;
                            session.transport_mut().0.abort_on_drop(false);
                            return Ok(Connection { session });
                        }
                        Err(error) => error,
                    };
                    drop(socket);
                    address = addresses.next().ok_or(error)?;
                    slot = self.acquire_slot().await?;
                }
            },
        )
        .await
        .map_err(|_| Kind::TimedOut)?
    }

    async fn acquire_slot(&'static self) -> Result<ConnectionSlot> {
        self.slots.acquire(1).await.map_err(|_| Kind::ResourceBusy)
    }

    async fn open<T: transport::Transport>(
        &self,
        transport: T,
        name: ServerName<'static>,
    ) -> Result<transport::Session<T>> {
        let file_system = self.manager.tls_file_system();
        self.minimum_time.load(file_system, &self.clock).await;
        let verifier = Arc::new(certificate::Verifier::new());
        let configuration = certificate::config(self.clock.clone(), verifier.clone())
            .map_err(transport::tls_error)?;
        let mut session = transport::Session::new(transport, configuration, name)?;
        let not_before = session.open(&verifier, file_system, &self.policy).await?;
        if let Some(not_before) = not_before {
            self.clock.raise(not_before);
            self.minimum_time.store(file_system, not_before).await;
        }
        Ok(session)
    }
}

/// An authenticated TLS byte stream.
///
/// A `write` encrypts the bytes and keeps the record. The next `write` or
/// `flush` sends it, so call `flush` to send the last record. `read`, `write` and
/// `flush` are cancel safe.
///
/// A `write` that meets records that the peer already sent keeps their plaintext for
/// later reads. This plaintext stays in the incoming buffer of the TLS slot.
///
/// After an error of the TLS protocol, each `write` returns the same error. A `read`
/// returns it after the unread plaintext.
///
/// Call [`close`](Self::close) at the end of each connection, also after an error. A drop
/// cannot wait: a dropped connection sends no `close_notify`, and its socket writes a
/// warning.
pub struct Connection {
    session: transport::Session<Socket>,
}

impl Connection {
    /// Send the records that wait and `close_notify`, close the socket and wait until
    /// the peer acknowledged these bytes. Do not wait for the `close_notify` of the peer.
    ///
    /// After an error, or after 2 seconds, abort the socket: bytes that the peer did not
    /// acknowledge are lost. Drop the connection after this call. The network stack then
    /// frees the socket buffers and the TLS slot, within 15 seconds at most.
    pub async fn close(&mut self) {
        let closed = embassy_time::with_timeout(CLOSE_TIMEOUT, async {
            self.session.close().await?;
            let socket = self.socket_mut();
            socket.close().await;
            socket.flush().await
        })
        .await;
        if !matches!(closed, Ok(Ok(()))) {
            self.socket_mut().close_forced().await;
        }
    }

    pub(crate) fn socket_mut(&mut self) -> &mut TcpSocket {
        &mut self.session.transport_mut().0
    }
}

impl embedded_io::ErrorType for Connection {
    type Error = Kind;
}

impl embedded_io_async::Read for Connection {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        self.session.read(buffer).await
    }
}

impl embedded_io_async::Write for Connection {
    async fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        self.session.write(buffer).await
    }

    async fn flush(&mut self) -> Result<()> {
        self.session.flush().await
    }
}

struct Socket(TcpSocket);

impl embedded_io::ErrorType for Socket {
    type Error = Kind;
}

impl embedded_io_async::Read for Socket {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        self.0.read(buffer).await
    }
}

impl embedded_io_async::Write for Socket {
    async fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        self.0.write(buffer).await
    }

    async fn flush(&mut self) -> Result<()> {
        self.0.flush().await
    }
}

fn buffer(length: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| Kind::OutOfMemory)?;
    bytes.resize(length, 0);
    Ok(bytes)
}
