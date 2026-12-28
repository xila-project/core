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
            // A failure and a cancelled call drop the socket.
            socket.abort_on_drop(true);
            match socket.connect(address, port).await {
                Ok(()) => {
                    socket.abort_on_drop(false);
                    return Ok(Self::Tcp(socket));
                }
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
impl Stream {
    /// End the connection when the peer sends nothing for one and a half times
    /// `keep_alive` seconds, the limit that an MQTT broker applies to its clients.
    /// Zero keeps the limit of [`Manager::new_tcp_socket`].
    ///
    /// The limit comes with TCP probes each half of `keep_alive`. Without them, a
    /// quiet connection with a living peer also reaches the limit.
    pub(crate) async fn set_keep_alive(&mut self, keep_alive: u16) {
        if keep_alive == 0 {
            return;
        }
        let socket = match self {
            Self::Tcp(socket) => socket,
            #[cfg(feature = "transport_layer_security")]
            Self::Tls(connection) => connection.socket_mut(),
        };
        let milliseconds = u64::from(keep_alive) * 500;
        socket
            .set_keep_alive(Some(crate::Duration::from_milliseconds(milliseconds)))
            .await;
        socket
            .set_timeout(Some(crate::Duration::from_milliseconds(3 * milliseconds)))
            .await;
    }
}

#[cfg(feature = "mqtt")]
impl Stream {
    /// End the connection. With `clean`, close it: the peer gets the data that waits, then
    /// the end of the stream. Abort it without `clean`, and when the close takes too long.
    /// `limit` applies to a plain connection. A TLS connection has the limit of its `close`.
    pub(crate) async fn end(&mut self, clean: bool, limit: embassy_time::Duration) {
        match self {
            Self::Tcp(socket) => {
                let closed = clean
                    && matches!(
                        embassy_time::with_timeout(limit, async {
                            socket.close().await;
                            socket.flush().await
                        })
                        .await,
                        Ok(Ok(()))
                    );
                if !closed {
                    socket.close_forced().await;
                }
            }
            #[cfg(feature = "transport_layer_security")]
            Self::Tls(connection) if clean => connection.close().await,
            #[cfg(feature = "transport_layer_security")]
            Self::Tls(connection) => connection.socket_mut().close_forced().await,
        }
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
