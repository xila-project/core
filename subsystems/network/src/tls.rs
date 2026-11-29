//! Bounded TLS 1.3 client connections owned by the network service.

// Rustls exposes the standard Arc in its provider and connection interfaces.
#![allow(clippy::disallowed_types)]

use alloc::{sync::Arc, vec::Vec};
use core::{num::NonZeroUsize, time::Duration};
use ed25519_dalek::VerifyingKey;
use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex,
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
mod signatures;
mod transport;

#[cfg(test)]
mod tests;

const RECEIVE_CAPACITY: usize = 16_384 + 256 + 5;
const TRANSMIT_CAPACITY: usize = 3072;
const MAXIMUM_PLAINTEXT_WRITE: usize = 2048;
const SOCKET_CAPACITY: usize = 4096;
type Slots = FairSemaphore<CriticalSectionRawMutex, 8>;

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

struct Clock {
    manager: &'static time::Manager<'static>,
    minimum_unix_time: Option<u64>,
}

impl core::fmt::Debug for Clock {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("Xila system clock")
    }
}

impl TimeProvider for Clock {
    fn current_time(&self) -> Option<UnixTime> {
        let seconds = self.manager.realtime_now().ok().and_then(|timestamp| {
            u64::try_from(timestamp.as_nanos().div_euclid(1_000_000_000)).ok()
        });
        let seconds = match (seconds, self.minimum_unix_time) {
            (Some(seconds), minimum) => seconds.max(minimum.unwrap_or(0)),
            (None, Some(minimum)) => minimum.checked_add(self.manager.uptime().as_secs())?,
            (None, None) => return None,
        };
        Some(UnixTime::since_unix_epoch(Duration::from_secs(seconds)))
    }
}

/// The network manager's shared TLS client and connection slot pool.
pub struct Service {
    manager: &'static Manager,
    policy: TrustPolicy,
    clock: Arc<Clock>,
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
            clock: Arc::new(Clock {
                manager: clock,
                minimum_unix_time: policy.minimum_unix_time,
            }),
            policy,
            slots: Slots::new(slots.get()),
        })
    }

    /// Resolve the peer and return an authenticated connection. Wait for a slot
    /// before allocating socket or TLS buffers. Dropping the returned connection
    /// or cancelling this call releases the slot.
    pub async fn connect(
        &self,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<Connection<'_>> {
        let name = ServerName::try_from(host)
            .map_err(|_| Kind::InvalidArgument)?
            .to_owned();
        embassy_time::with_timeout(
            embassy_time::Duration::from_millis(
                u64::try_from(timeout.as_millis()).map_err(|_| Kind::InvalidArgument)?,
            ),
            async {
                let slot = self
                    .slots
                    .acquire(1)
                    .await
                    .map_err(|_| Kind::ResourceBusy)?;
                let addresses = self
                    .manager
                    .resolve(host, DnsQueryKind::A | DnsQueryKind::Aaaa, true, None)
                    .await
                    .map_err(|error| error.kind())?;
                let mut last_error = Kind::HostUnreachable;
                for address in addresses {
                    let mut socket = self
                        .manager
                        .new_tcp_socket(SOCKET_CAPACITY, SOCKET_CAPACITY, None)
                        .await?;
                    match socket.connect(address, port).await {
                        Ok(()) => {
                            let session = self.open(Socket(socket), name).await?;
                            return Ok(Connection {
                                session,
                                _slot: slot,
                            });
                        }
                        Err(error) => last_error = error,
                    }
                }
                Err(last_error)
            },
        )
        .await
        .map_err(|_| Kind::TimedOut)?
    }

    async fn open<T: transport::Transport>(
        &self,
        transport: T,
        name: ServerName<'static>,
    ) -> Result<transport::Session<T>> {
        let verifier = Arc::new(certificate::Verifier::new());
        let configuration = certificate::config(self.clock.clone(), verifier.clone())
            .map_err(transport::tls_error)?;
        let mut session = transport::Session::new(transport, configuration, name)?;
        session
            .open(&verifier, self.manager.tls_file_system(), &self.policy)
            .await?;
        Ok(session)
    }
}

/// An authenticated TLS byte stream. Drop it after cancelling a write.
pub struct Connection<'a> {
    session: transport::Session<Socket>,
    _slot: SemaphoreReleaser<'a, Slots>,
}

impl embedded_io::ErrorType for Connection<'_> {
    type Error = Kind;
}

impl embedded_io_async::Read for Connection<'_> {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        self.session.read(buffer).await
    }
}

impl embedded_io_async::Write for Connection<'_> {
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
