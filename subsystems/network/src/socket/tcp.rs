use core::{
    future::poll_fn,
    task::{Context, Poll},
};

use crate::{Duration, IpAddress, IpEndpoint, IpListenEndpoint, Port, SocketContext};
use embassy_futures::block_on;
use io_error::{Kind, Result};
use smoltcp::socket::tcp;

#[repr(transparent)]
pub struct TcpSocket {
    context: SocketContext,
}

impl TcpSocket {
    pub(crate) fn new(context: SocketContext) -> Self {
        Self { context }
    }
    #[cfg(feature = "transport_layer_security")]
    pub(crate) fn retain_tls_slot(&mut self, slot: crate::tls::ConnectionSlot) {
        self.context.tls_slot = Some(slot);
    }

    pub async fn with<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&tcp::Socket<'static>) -> R,
    {
        self.context.with(f).await
    }

    pub async fn with_mutable<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&mut tcp::Socket<'static>) -> R,
    {
        self.context.with_mutable(f).await
    }

    pub fn poll_with<F, R>(&self, context: &mut Context<'_>, f: F) -> Poll<R>
    where
        F: FnOnce(&tcp::Socket, &mut Context<'_>) -> Poll<R>,
    {
        self.context.poll_with(context, f)
    }

    pub fn poll_with_mutable<F, R>(&self, context: &mut Context<'_>, f: F) -> Poll<R>
    where
        F: FnOnce(&mut tcp::Socket, &mut Context<'_>) -> Poll<R>,
    {
        self.context.poll_with_mutable(context, f)
    }

    pub async fn set_timeout(&mut self, timeout: Option<Duration>) {
        let timeout = timeout.map(Duration::into_smoltcp);

        self.with_mutable(|socket| socket.set_timeout(timeout))
            .await
    }

    /// Listen on `port` if the socket is closed, then wait for a connection.
    ///
    /// Return `ConnectionReset` if the connection ended before this call saw it. A new
    /// call on the closed socket listens again.
    pub async fn accept(
        &mut self,
        address: Option<impl Into<IpAddress>>,
        port: impl Into<Port>,
    ) -> Result<()> {
        let endpoint = IpListenEndpoint::new(address.map(Into::into), port.into()).into_smoltcp();

        let started_listening = self
            .with_mutable(|s| -> Result<bool> {
                if s.state() == tcp::State::Closed {
                    s.listen(endpoint).map_err(|e| match e {
                        tcp::ListenError::InvalidState => Kind::InvalidState,
                        tcp::ListenError::Unaddressable => Kind::InvalidArgument,
                    })?;
                    Ok(true)
                } else {
                    Ok(false)
                }
            })
            .await?;
        if started_listening {
            self.context.closed = false;
            self.context.was_connected = false;
        }

        poll_fn(|cx| {
            self.poll_with_mutable(cx, |s, cx| match s.state() {
                tcp::State::Listen | tcp::State::SynSent | tcp::State::SynReceived => {
                    s.register_send_waker(cx.waker());
                    Poll::Pending
                }
                tcp::State::Closed | tcp::State::TimeWait => {
                    Poll::Ready(Err(Kind::ConnectionReset))
                }
                _ => Poll::Ready(Ok(())),
            })
        })
        .await?;
        self.context.was_connected = true;
        Ok(())
    }

    pub async fn connect(
        &mut self,
        address: impl Into<IpAddress>,
        port: impl Into<Port>,
    ) -> Result<()> {
        let endpoint = IpEndpoint::new(address.into(), port.into()).into_smoltcp();

        self.context
            .stack
            .with_mutable(|stack| {
                let local_port = stack.get_next_port().into_inner();

                let socket: &mut tcp::Socket<'static> = stack.sockets.get_mut(self.context.handle);

                match socket.connect(stack.interface.context(), endpoint, local_port) {
                    Ok(()) => Ok(()),
                    Err(tcp::ConnectError::InvalidState) => Err(Kind::InvalidState),
                    Err(tcp::ConnectError::Unaddressable) => Err(Kind::HostUnreachable),
                }
            })
            .await?;
        self.context.closed = false;
        self.context.was_connected = false;

        poll_fn(|cx| {
            self.poll_with_mutable(cx, |socket, cx| match socket.state() {
                tcp::State::Closed | tcp::State::TimeWait => {
                    Poll::Ready(Err(Kind::ConnectionReset))
                }
                tcp::State::Listen => unreachable!(),
                tcp::State::SynSent | tcp::State::SynReceived => {
                    socket.register_send_waker(cx.waker());
                    Poll::Pending
                }
                _ => Poll::Ready(Ok(())),
            })
        })
        .await?;
        self.context.was_connected = true;
        Ok(())
    }

    pub async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        poll_fn(|cx| {
            self.poll_with_mutable(cx, |s, cx| match s.recv_slice(buffer) {
                Ok(0) if buffer.is_empty() => Poll::Ready(Ok(0)),
                Ok(0) if !s.may_recv() => Poll::Ready(Ok(0)),
                Ok(0) => {
                    s.register_recv_waker(cx.waker());
                    Poll::Pending
                }
                Ok(n) => Poll::Ready(Ok(n)),
                Err(tcp::RecvError::Finished) => Poll::Ready(Ok(0)),
                Err(tcp::RecvError::InvalidState) => {
                    Poll::Ready(Err(if self.context.was_connected && !self.context.closed {
                        Kind::ConnectionReset
                    } else {
                        Kind::NotConnected
                    }))
                }
            })
        })
        .await
    }

    pub async fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }

        poll_fn(|cx| {
            self.poll_with_mutable(cx, |s, cx| match s.send_slice(buffer) {
                Ok(0) => {
                    s.register_send_waker(cx.waker());
                    Poll::Pending
                }
                Ok(n) => Poll::Ready(Ok(n)),
                Err(tcp::SendError::InvalidState) => {
                    let send_closed = self.context.closed
                        || matches!(
                            s.state(),
                            tcp::State::FinWait1
                                | tcp::State::FinWait2
                                | tcp::State::Closing
                                | tcp::State::LastAck
                                | tcp::State::TimeWait
                        );
                    Poll::Ready(Err(if send_closed {
                        Kind::BrokenPipe
                    } else if self.context.was_connected {
                        Kind::ConnectionReset
                    } else {
                        Kind::NotConnected
                    }))
                }
            })
        })
        .await
    }

    pub async fn flush(&mut self) -> Result<()> {
        poll_fn(|cx| {
            self.poll_with_mutable(cx, |s, cx| {
                let data_pending = (s.send_queue() > 0) && s.state() != tcp::State::Closed;
                let fin_pending = matches!(
                    s.state(),
                    tcp::State::FinWait1 | tcp::State::Closing | tcp::State::LastAck
                );
                let rst_pending = s.state() == tcp::State::Closed && s.remote_endpoint().is_some();

                if data_pending || fin_pending || rst_pending {
                    s.register_send_waker(cx.waker());
                    Poll::Pending
                } else {
                    Poll::Ready(Ok(()))
                }
            })
        })
        .await
    }

    pub async fn close(&mut self) {
        self.context.closed = true;
        self.with_mutable(tcp::Socket::close).await
    }

    pub async fn close_forced(&mut self) {
        self.context.closed = true;
        self.with_mutable(tcp::Socket::abort).await
    }

    pub async fn get_read_capacity(&self) -> usize {
        self.with(tcp::Socket::recv_capacity).await
    }

    pub async fn get_write_capacity(&self) -> usize {
        self.with(tcp::Socket::send_capacity).await
    }

    pub async fn get_write_queue_size(&self) -> usize {
        self.with(tcp::Socket::send_queue).await
    }

    pub async fn get_read_queue_size(&self) -> usize {
        self.with(tcp::Socket::recv_queue).await
    }

    pub async fn get_local_endpoint(&self) -> Result<Option<(IpAddress, Port)>> {
        let endpoint = self.with(tcp::Socket::local_endpoint).await;

        Ok(endpoint.map(|e| (IpAddress::from_smoltcp(&e.addr), Port::from_inner(e.port))))
    }

    pub async fn get_remote_endpoint(&self) -> Result<Option<(IpAddress, Port)>> {
        let endpoint = self.with(tcp::Socket::remote_endpoint).await;

        Ok(endpoint.map(|e| (IpAddress::from_smoltcp(&e.addr), Port::from_inner(e.port))))
    }

    pub async fn set_keep_alive(&mut self, keep_alive: Option<Duration>) {
        let keep_alive = keep_alive.map(Duration::into_smoltcp);
        self.with_mutable(|socket| socket.set_keep_alive(keep_alive))
            .await
    }

    pub async fn set_hop_limit(&mut self, hop_limit: Option<u8>) {
        self.with_mutable(|socket| socket.set_hop_limit(hop_limit))
            .await
    }

    pub async fn can_read(&self) -> bool {
        self.with(tcp::Socket::can_recv).await
    }

    pub async fn can_write(&self) -> bool {
        self.with(tcp::Socket::can_send).await
    }

    pub async fn may_read(&self) -> bool {
        self.with(tcp::Socket::may_recv).await
    }

    pub async fn may_write(&self) -> bool {
        self.with(tcp::Socket::may_send).await
    }
}

impl Drop for TcpSocket {
    fn drop(&mut self) {
        if self.context.closed {
            return;
        }
        log::warning!("TCP socket dropped without being closed. Forcing closure.");
        block_on(self.with_mutable(tcp::Socket::close));
    }
}

#[cfg(test)]
mod tests;
