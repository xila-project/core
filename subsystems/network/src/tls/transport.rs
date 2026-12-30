use alloc::{sync::Arc, vec::Vec};
use core::ops::Range;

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
    Close,
}

enum Action {
    Continue,
    Receive,
    Transmit,
    Written(usize),
    Finished(usize),
    /// The peer closed its direction with `close_notify`. This is not a failure.
    PeerClosed,
}

pub(super) struct Session<T> {
    transport: T,
    connection: UnbufferedClientConnection,
    /// Unread plaintext, then a gap, then the received records:
    ///
    /// `0..plaintext.start`: read. `plaintext`: unread. `plaintext.end..records`:
    /// free. `records..filled`: not processed yet. The gap is always large enough
    /// for the plaintext of the last processed record, because a record is longer
    /// than its plaintext.
    incoming: Vec<u8>,
    /// Empty only as `0..0`, after `discard_processed`.
    plaintext: Range<usize>,
    records: usize,
    filled: usize,
    /// End of the complete records that `plaintext_handshake` inspected.
    inspected: usize,
    plaintext_handshake: Handshake,
    outgoing: Vec<u8>,
    written: usize,
    pending: usize,
    peer_closed: bool,
    /// The first error of the TLS protocol. The records and the state of Rustls are
    /// not usable after it, so no later operation processes them.
    failure: Option<Kind>,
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
            plaintext: 0..0,
            records: 0,
            filled: 0,
            inspected: 0,
            plaintext_handshake: Handshake::new(),
            outgoing: buffer(TRANSMIT_CAPACITY)?,
            written: 0,
            pending: 0,
            peer_closed: false,
            failure: None,
        })
    }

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
                Action::Finished(_) if authenticated => {
                    // Data that arrives with the server handshake can finish the
                    // operation before the client Finished message leaves.
                    self.transmit().await?;
                    return Ok(not_before);
                }
                Action::Finished(_) => return Err(Kind::PermissionDenied),
                Action::Receive => self.receive().await?,
                Action::Transmit => self.transmit().await?,
                Action::Continue => {}
                Action::Written(_) => return Err(Kind::ProtocolError),
                Action::PeerClosed => return Err(Kind::ConnectionAborted),
            }
        }
    }

    pub(super) async fn read(&mut self, destination: &mut [u8]) -> Result<usize> {
        if destination.is_empty() {
            return Ok(0);
        }
        if !self.plaintext.is_empty() {
            let count = self.plaintext.len().min(destination.len());
            let start = self.plaintext.start;
            destination[..count].copy_from_slice(&self.incoming[start..start + count]);
            self.plaintext.start += count;
            if self.plaintext.is_empty() {
                self.discard_processed();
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

    /// Give the records that wait and `close_notify` to the transport.
    pub(super) async fn close(&mut self) -> Result<()> {
        self.transfer(Operation::Close).await?;
        self.transmit().await
    }

    async fn transfer(&mut self, mut operation: Operation<'_>) -> Result<usize> {
        if let Some(error) = self.failure {
            return Err(error);
        }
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
                Action::PeerClosed => return Err(Kind::ConnectionAborted),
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

    /// Move the received records to the start of the buffer. Clear the bytes
    /// behind them, because they can hold plaintext that the caller already read.
    fn discard_processed(&mut self) {
        if self.records == 0 {
            return;
        }
        self.incoming.copy_within(self.records..self.filled, 0);
        let filled = self.filled - self.records;
        self.incoming[filled..self.filled].fill(0);
        self.filled = filled;
        self.inspected -= self.records;
        self.records = 0;
        self.plaintext = 0..0;
    }

    /// Check the positions in `incoming` after an operation on an open connection.
    /// Not for a fragmented handshake message, because Rustls joins it in place.
    #[cfg(test)]
    pub(super) fn assert_consistent(&self) {
        assert!(self.plaintext.end <= self.records);
        assert!(self.plaintext.start < self.plaintext.end || self.records == 0);
        // The inspection of the next records must start at a record header.
        let mut position = self.records;
        while let Some([.., high, low]) = self.incoming[position..self.filled].first_chunk::<5>() {
            let end = position + 5 + usize::from(u16::from_be_bytes([*high, *low]));
            if end > self.filled {
                break;
            }
            position = end;
        }
        assert_eq!(position, self.inspected);
        assert!(self.incoming[self.filled..].iter().all(|&byte| byte == 0));
    }

    /// After the handshake, only a read without unread plaintext comes here: a write
    /// never waits for a record. Thus unread plaintext cannot block the connection.
    /// A full buffer has a record or a fragmented handshake message that is too long.
    async fn receive(&mut self) -> Result<()> {
        if self.filled == self.incoming.len() {
            return Err(*self.failure.insert(Kind::ProtocolError));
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
            .map_err(|error| *self.failure.insert(tls_error(error)))?;
        Ok(())
    }

    fn advance(&mut self, operation: &mut Operation<'_>) -> Result<Action> {
        let (processed, records) = self.incoming[..self.filled].split_at_mut(self.records);
        let status = self.connection.process_tls_records(records);
        let mut discard = status.discard;
        // Rustls gives a copy of the plaintext and borrows the records with it. Its
        // position in the record is not known here: Rustls removes the padding and
        // joins handshake messages in place. So leave the plaintext in Rustls, move
        // the processed records out of the borrow, and call again. The second call
        // gives the same plaintext and discards nothing.
        let record_in_use =
            discard != 0 && matches!(status.state, Ok(ConnectionState::ReadTraffic(_)));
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
            ConnectionState::ReadTraffic(_) if record_in_use => Ok(Action::Continue),
            ConnectionState::ReadTraffic(mut data) => {
                let record = data
                    .next_record()
                    .ok_or(Kind::ProtocolError)?
                    .map_err(tls_error)?;
                discard += record.discard;
                // A read comes here only without unread plaintext. The other
                // operations keep the plaintext for later reads.
                let count = match operation {
                    Operation::Read(destination) => {
                        let count = record.payload.len().min(destination.len());
                        destination[..count].copy_from_slice(&record.payload[..count]);
                        count
                    }
                    _ => 0,
                };
                let remainder = &record.payload[count..];
                let end = self.plaintext.end + remainder.len();
                processed
                    .get_mut(self.plaintext.end..end)
                    .ok_or(Kind::ProtocolError)?
                    .copy_from_slice(remainder);
                self.plaintext.end = end;
                match operation {
                    Operation::Handshake => Ok(Action::Finished(0)),
                    Operation::Read(_) if count != 0 => Ok(Action::Finished(count)),
                    _ => Ok(Action::Continue),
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
                Operation::Close => {
                    self.pending = data
                        .queue_close_notify(&mut self.outgoing)
                        .map_err(|_| Kind::ProtocolError)?;
                    Ok(Action::Written(0))
                }
            },
            state @ (ConnectionState::PeerClosed | ConnectionState::Closed) => {
                self.peer_closed = true;
                match operation {
                    Operation::Read(_) => Ok(Action::Finished(0)),
                    // Rustls reports the close of the peer one time. Then it permits
                    // our `close_notify`. `Closed` means that we sent it.
                    Operation::Close if matches!(state, ConnectionState::PeerClosed) => {
                        Ok(Action::Continue)
                    }
                    Operation::Close => Ok(Action::Finished(0)),
                    _ => Ok(Action::PeerClosed),
                }
            }
            _ => Err(Kind::ProtocolError),
        })();
        // Rustls can consume input even when the operation returns an error.
        self.records += discard;
        if self.plaintext.is_empty() && !record_in_use {
            self.discard_processed();
        }
        self.failure = action.as_ref().err().copied();
        action
    }
}

pub(super) fn tls_error(error: Error) -> Kind {
    log::warning!("TLS: {error:?}");
    match error {
        Error::InvalidCertificate(_) | Error::NoCertificatesPresented => Kind::PermissionDenied,
        Error::FailedToGetCurrentTime => Kind::InvalidState,
        Error::FailedToGetRandomBytes => Kind::InputOutput,
        _ => Kind::ProtocolError,
    }
}
