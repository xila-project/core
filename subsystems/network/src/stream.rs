//! The byte stream of one client connection: an MQTT session or a TCP client device.

#[cfg(all(feature = "mqtt", feature = "transport_layer_security"))]
use core::time::Duration;

use io_error::{Kind, Result};

use crate::{DnsQueryKind, Manager, TcpSocket};

/// The size of each TCP buffer of a plain connection, in bytes.
const SOCKET_BUFFER_SIZE: usize = 1024;

/// A plain TCP connection or, with the `transport_layer_security` feature, a
/// verified TLS connection. One type serves both, so the client code exists once.
pub(crate) enum Stream {
    Tcp(TcpSocket),
    #[cfg(all(feature = "mqtt", feature = "transport_layer_security"))]
    // Boxed: a TLS connection is much larger than a TCP socket handle.
    Tls(alloc::boxed::Box<crate::tls::Connection>),
}

impl Stream {
    /// Resolve the host and connect to it. Try each resolved address in turn.
    pub(crate) async fn connect_tcp(manager: &Manager, host: &str, port: u16) -> Result<Self> {
        let addresses = manager
            .resolve(host, DnsQueryKind::A | DnsQueryKind::Aaaa, true, None)
            .await
            .map_err(|error| error.kind())?;
        let mut last_error = Kind::HostUnreachable;
        for address in addresses {
            let mut socket = manager
                .new_tcp_socket(SOCKET_BUFFER_SIZE, SOCKET_BUFFER_SIZE, None)
                .await?;
            match socket.connect(address, port).await {
                Ok(()) => return Ok(Self::Tcp(socket)),
                Err(error) => last_error = error,
            }
        }
        Err(last_error)
    }

    #[cfg(all(feature = "mqtt", feature = "transport_layer_security"))]
    pub(crate) async fn connect_tls(
        service: &'static crate::tls::Service,
        host: &str,
        port: u16,
        timeout: Duration,
    ) -> Result<Self> {
        // The future of the connection and handshake is large. Boxing it keeps that memory out
        // of the future of every session, including the plain TCP sessions.
        let connection = alloc::boxed::Box::pin(service.connect(host, port, timeout)).await?;
        Ok(Self::Tls(alloc::boxed::Box::new(connection)))
    }
}

#[cfg(feature = "mqtt")]
impl embedded_io::ErrorType for Stream {
    type Error = Kind;
}

#[cfg(feature = "mqtt")]
impl embedded_io_async::Read for Stream {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        match self {
            Self::Tcp(socket) => socket.read(buffer).await,
            #[cfg(feature = "transport_layer_security")]
            Self::Tls(connection) => embedded_io_async::Read::read(connection, buffer).await,
        }
    }
}

#[cfg(feature = "mqtt")]
impl embedded_io_async::Write for Stream {
    async fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        match self {
            Self::Tcp(socket) => socket.write(buffer).await,
            #[cfg(feature = "transport_layer_security")]
            Self::Tls(connection) => embedded_io_async::Write::write(connection, buffer).await,
        }
    }

    async fn flush(&mut self) -> Result<()> {
        match self {
            Self::Tcp(socket) => socket.flush().await,
            #[cfg(feature = "transport_layer_security")]
            Self::Tls(connection) => embedded_io_async::Write::flush(connection).await,
        }
    }
}
