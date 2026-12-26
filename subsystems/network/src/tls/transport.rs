use alloc::{sync::Arc, vec::Vec};

use embedded_io_async::{Read, Write};
use io_error::{Kind, Result};
use rustls::{
    ClientConfig, Error, client::UnbufferedClientConnection, pki_types::ServerName,
    unbuffered::ConnectionState,
};

use super::{
    MAXIMUM_PLAINTEXT_WRITE, RECEIVE_CAPACITY, TRANSMIT_CAPACITY, buffer, handshake::Handshake,
};

pub(super) trait Transport: Read<Error = Kind> + Write<Error = Kind> {}

impl<T: Read<Error = Kind> + Write<Error = Kind>> Transport for T {}

enum Operation<'a> {
    Handshake,
    Read(&'a mut [u8]),
    Write(&'a [u8]),
}

enum Action {
    Continue,
    Receive,
    Transmit,
    Written(usize),
    Finished(usize),
}

pub(super) struct Session<T> {
    transport: T,
    connection: UnbufferedClientConnection,
    incoming: Vec<u8>,
    filled: usize,
    inspected: usize,
    plaintext_handshake: Handshake,
    outgoing: Vec<u8>,
    written: usize,
    pending: usize,
    plaintext: Vec<u8>,
    plaintext_offset: usize,
    peer_closed: bool,
}

impl<T: Transport> Session<T> {
    pub(super) fn new(
        transport: T,
        config: ClientConfig,
        name: ServerName<'static>,
    ) -> Result<Self> {
        let connection =
            UnbufferedClientConnection::new(Arc::new(config), name).map_err(tls_error)?;
        Ok(Self {
            transport,
            connection,
            incoming: buffer(RECEIVE_CAPACITY)?,
            filled: 0,
            inspected: 0,
            plaintext_handshake: Handshake::new(),
            outgoing: buffer(TRANSMIT_CAPACITY)?,
            written: 0,
            pending: 0,
            plaintext: Vec::new(),
            plaintext_offset: 0,
            peer_closed: false,
        })
    }

    #[cfg(feature = "mqtt")]
    pub(super) fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Complete the handshake. Return the start of the validity period of the
    /// verified server certificate, in Unix seconds.
    pub(super) async fn open(
        &mut self,
        verifier: &super::certificate::Verifier,
        file_system: &virtual_file_system::VirtualFileSystem,
        policy: &super::TrustPolicy,
    ) -> Result<Option<u64>> {
        let mut authenticated = false;
        let mut not_before = None;
        loop {
            let action = self.advance(&mut Operation::Handshake)?;
            if verifier.has_peer() {
                if authenticated {
                    return Err(Kind::ProtocolError);
                }
                not_before = verifier
                    .authenticate(
                        file_system,
                        &policy.key,
                        #[cfg(feature = "transport_layer_security_recovery")]
                        policy.recovery,
                    )
                    .await?;
                authenticated = true;
            }
            match action {
                Action::Finished(_) if authenticated => return Ok(not_before),
                Action::Finished(_) => return Err(Kind::PermissionDenied),
                Action::Receive => self.receive().await?,
                Action::Transmit => self.transmit().await?,
                Action::Continue => {}
                Action::Written(_) => return Err(Kind::ProtocolError),
            }
        }
    }

    pub(super) async fn read(&mut self, destination: &mut [u8]) -> Result<usize> {
        if destination.is_empty() {
            return Ok(0);
        }
        if !self.plaintext.is_empty() {
            let remaining = &self.plaintext[self.plaintext_offset..];
            let count = remaining.len().min(destination.len());
            destination[..count].copy_from_slice(&remaining[..count]);
            self.plaintext_offset += count;
            if self.plaintext_offset == self.plaintext.len() {
                self.plaintext = Vec::new();
                self.plaintext_offset = 0;
            }
            return Ok(count);
        }
        if self.peer_closed {
            return Ok(0);
        }
        self.transfer(Operation::Read(destination)).await
    }

    /// Encrypt up to one record of `source`. The record leaves the session at
    /// the next `write` or `flush`. Cancel safe: a cancelled call either
    /// consumed nothing or returned the count it consumed.
    pub(super) async fn write(&mut self, source: &[u8]) -> Result<usize> {
        if source.is_empty() {
            return Ok(0);
        }
        self.transfer(Operation::Write(
            &source[..source.len().min(MAXIMUM_PLAINTEXT_WRITE)],
        ))
        .await
    }

    pub(super) async fn flush(&mut self) -> Result<()> {
        self.transmit().await?;
        self.transport.flush().await
    }

    async fn transfer(&mut self, mut operation: Operation<'_>) -> Result<usize> {
        self.transmit().await?;
        loop {
            match self.advance(&mut operation)? {
                Action::Continue => {}
                Action::Receive => self.receive().await?,
                Action::Transmit => self.transmit().await?,
                Action::Finished(count) => return Ok(count),
                // The record waits in `outgoing`. The next `write` or `flush` sends
                // it. Sending it here would make a cancelled write consume the
                // plaintext without telling the caller.
                Action::Written(count) => return Ok(count),
            }
        }
    }

    async fn transmit(&mut self) -> Result<()> {
        while self.written < self.pending {
            let count = self
                .transport
                .write(&self.outgoing[self.written..self.pending])
                .await?;
            if count == 0 {
                return Err(Kind::BrokenPipe);
            }
            self.written += count;
        }
        self.written = 0;
        self.pending = 0;
        Ok(())
    }

    async fn receive(&mut self) -> Result<()> {
        if self.filled == self.incoming.len() {
            return Err(Kind::ProtocolError);
        }
        let count = self
            .transport
            .read(&mut self.incoming[self.filled..])
            .await?;
        if count == 0 {
            return Err(Kind::ConnectionReset);
        }
        self.filled += count;
        // Inspect raw records before Rustls decrypts or coalesces them in place.
        self.inspected += self
            .plaintext_handshake
            .inspect_records(&self.incoming[self.inspected..self.filled])
            .map_err(tls_error)?;
        Ok(())
    }

    fn advance(&mut self, operation: &mut Operation<'_>) -> Result<Action> {
        let status = self
            .connection
            .process_tls_records(&mut self.incoming[..self.filled]);
        let mut discard = status.discard;
        let action = (|| match status.state.map_err(tls_error)? {
            ConnectionState::EncodeTlsData(mut data) => {
                self.pending += data
                    .encode(&mut self.outgoing[self.pending..])
                    .map_err(|_| Kind::ProtocolError)?;
                Ok(Action::Continue)
            }
            ConnectionState::TransmitTlsData(data) => {
                // The offset in transmit retains partial progress across polls.
                data.done();
                Ok(Action::Transmit)
            }
            ConnectionState::BlockedHandshake => Ok(Action::Receive),
            ConnectionState::ReadTraffic(_) if matches!(operation, Operation::Handshake) => {
                Ok(Action::Finished(0))
            }
            ConnectionState::ReadTraffic(mut data) => {
                let record = data
                    .next_record()
                    .ok_or(Kind::ProtocolError)?
                    .map_err(tls_error)?;
                discard += record.discard;
                // A write that meets received records keeps their plaintext for later
                // reads. The incoming buffer bounds the size of this plaintext: at most
                // `RECEIVE_CAPACITY` bytes of records wait there, so at most about 16.6 KB
                // beyond the buffers of the TLS slot. Each record adds one allocation (exact
                // size), so many small records on a fragmented heap can fail with
                // `OutOfMemory`.
                let count = match operation {
                    Operation::Read(destination) if self.plaintext.is_empty() => {
                        let count = record.payload.len().min(destination.len());
                        destination[..count].copy_from_slice(&record.payload[..count]);
                        count
                    }
                    _ => 0,
                };
                let remainder = &record.payload[count..];
                if !remainder.is_empty() {
                    self.plaintext
                        .try_reserve_exact(remainder.len())
                        .map_err(|_| Kind::OutOfMemory)?;
                    self.plaintext.extend_from_slice(remainder);
                }
                if count == 0 {
                    Ok(Action::Continue)
                } else {
                    Ok(Action::Finished(count))
                }
            }
            ConnectionState::WriteTraffic(mut data) => match operation {
                Operation::Handshake => Ok(Action::Finished(0)),
                Operation::Read(_) => Ok(Action::Receive),
                Operation::Write(source) => {
                    self.pending = data
                        .encrypt(source, &mut self.outgoing)
                        .map_err(|_| Kind::ProtocolError)?;
                    Ok(Action::Written(source.len()))
                }
            },
            ConnectionState::PeerClosed | ConnectionState::Closed => {
                self.peer_closed = true;
                match operation {
                    Operation::Read(_) => Ok(Action::Finished(0)),
                    _ => Err(Kind::ConnectionAborted),
                }
            }
            _ => Err(Kind::ProtocolError),
        })();
        // Rustls can consume input even when the operation returns an error.
        self.incoming.copy_within(discard..self.filled, 0);
        self.filled -= discard;
        self.inspected -= discard;
        action
    }
}

pub(super) fn tls_error(error: Error) -> Kind {
    log::warning!("TLS: {error}");
    match error {
        Error::InvalidCertificate(_) | Error::NoCertificatesPresented => Kind::PermissionDenied,
        Error::FailedToGetCurrentTime => Kind::InvalidState,
        Error::FailedToGetRandomBytes => Kind::InputOutput,
        _ => Kind::ProtocolError,
    }
}
