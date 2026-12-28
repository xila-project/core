use core::{
    future::poll_fn,
    task::{Context, Poll},
};

use crate::{
    Duration, IpAddress, IpEndpoint, IpListenEndpoint, Port, SocketContext, manager::StackInner,
};
use embassy_futures::block_on;
use io_error::{Kind, Result};
use smoltcp::socket::tcp;

pub struct TcpSocket {
    context: SocketContext,
    /// Set while a connection is not established. See [`abort_on_drop`](Self::abort_on_drop).
    abort_on_drop: bool,
}

impl TcpSocket {
    pub(crate) fn new(context: SocketContext) -> Self {
        Self {
            context,
            abort_on_drop: false,
        }
    }

    /// Let a drop abort the connection, without a warning. Set this while a
    /// connection is not established: a failed or cancelled connection then
    /// frees the socket at once. A drop cannot wait, so it cannot close.
    #[cfg_attr(
        not(any(
            feature = "mqtt",
            feature = "tcp_client_device",
            feature = "transport_layer_security"
        )),
        expect(dead_code, reason = "no client is built")
    )]
    pub(crate) fn abort_on_drop(&mut self, abort: bool) {
        self.abort_on_drop = abort;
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

    /// Run `f` on the socket. Return `None` when another task holds the stack.
    #[cfg(feature = "tcp_client_device")]
    pub(crate) fn try_with<R>(&self, f: impl FnOnce(&tcp::Socket<'static>) -> R) -> Option<R> {
        self.context
            .stack
            .try_with(|stack| f(stack.sockets.get(self.context.handle)))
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

    /// Set how long the peer can send nothing before the connection ends, or remove the
    /// limit. A living peer answers each keep-alive packet, so a limit below the interval
    /// of [`set_keep_alive`](Self::set_keep_alive) also ends a silent, healthy connection.
    pub async fn set_timeout(&mut self, timeout: Option<Duration>) {
        let timeout = timeout.map(Duration::into_smoltcp);

        self.with_mutable(|socket| socket.set_timeout(timeout))
            .await
    }

    /// Listen on `endpoint`, with a time limit for each handshake (decision
    /// record 0455). Do not listen on the smoltcp socket directly, because
    /// that does not start the limit.
    pub async fn listen(&mut self, endpoint: IpListenEndpoint) -> Result<()> {
        let endpoint = endpoint.into_smoltcp();
        self.context
            .stack
            .with_mutable(|stack| {
                stack.handshake_limit = Some(StackInner::limit_handshake);
                let socket: &mut tcp::Socket<'static> = stack.sockets.get_mut(self.context.handle);
                socket.listen(endpoint).map_err(|e| match e {
                    tcp::ListenError::InvalidState => Kind::InvalidState,
                    tcp::ListenError::Unaddressable => Kind::InvalidArgument,
                })
            })
            .await?;
        self.context.closed = false;
        self.context.was_connected = false;
        Ok(())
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
        let endpoint = IpListenEndpoint::new(address.map(Into::into), port.into());

        if self.with(|s| s.state() == tcp::State::Closed).await {
            self.listen(endpoint).await?;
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

    /// Read received data. Return `Ok(0)` after the peer closes its side, also
    /// when the connection is reset or [`close_forced`](Self::close_forced) runs
    /// after that.
    ///
    /// When the peer did not close its side, return `ConnectionReset` if the
    /// connection ends, and `NotConnected` without a connection or after
    /// `close_forced`. A time limit of [`set_timeout`](Self::set_timeout) that
    /// expires also reports `ConnectionReset`, because the socket does not
    /// record why it closed.
    pub async fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        poll_fn(|cx| {
            // A cancelled `accept` or `connect` does not record its connection,
            // so a transfer records it. A held stack lock does not show one.
            let mut connected = false;
            let result = self.poll_with_mutable(cx, |s, cx| {
                let received = s.recv_slice(buffer);
                connected = !matches!(received, Err(tcp::RecvError::InvalidState));
                match received {
                    Ok(0) if buffer.is_empty() => Poll::Ready(Ok(0)),
                    Ok(0) if !s.may_recv() => Poll::Ready(Ok(0)),
                    Ok(0) => {
                        s.register_recv_waker(cx.waker());
                        Poll::Pending
                    }
                    Ok(n) => Poll::Ready(Ok(n)),
                    Err(tcp::RecvError::Finished) => Poll::Ready(Ok(0)),
                    Err(tcp::RecvError::InvalidState) => {
                        Poll::Ready(Err(if self.context.was_connected {
                            Kind::ConnectionReset
                        } else {
                            Kind::NotConnected
                        }))
                    }
                }
            });
            self.context.was_connected |= connected;
            result
        })
        .await
    }

    /// Queue data to send and return the number of queued bytes.
    ///
    /// Return `BrokenPipe` after this side closes. Return `ConnectionReset`
    /// when the connection ends without a close, also when a time limit of
    /// [`set_timeout`](Self::set_timeout) expires.
    pub async fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }

        poll_fn(|cx| {
            let mut connected = false;
            let result = self.poll_with_mutable(cx, |s, cx| {
                let sent = s.send_slice(buffer);
                connected = sent.is_ok();
                match sent {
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
                }
            });
            self.context.was_connected |= connected;
            result
        })
        .await
    }

    /// Wait until the peer acknowledges the data.
    ///
    /// Return `ConnectionReset` if the connection ended without a close on a socket with
    /// a time limit. This function then does not wait for the reset packet to leave.
    pub async fn flush(&mut self) -> Result<()> {
        poll_fn(|cx| {
            self.poll_with_mutable(cx, |s, cx| {
                // A time limit aborted the connection. The reset may never leave a
                // lost network, so do not wait for it.
                // An abort without a time limit still waits, so that its peer gets
                // the reset.
                if !self.context.closed
                    && s.timeout().is_some()
                    && s.state() == tcp::State::Closed
                    && s.remote_endpoint().is_some()
                {
                    return Poll::Ready(Err(Kind::ConnectionReset));
                }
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
        // A later read reports `NotConnected`, not a reset by the peer.
        self.context.was_connected = false;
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
        // One `block_on` serves both ends, which saves flash.
        let end: fn(&mut tcp::Socket<'static>) = if self.abort_on_drop {
            tcp::Socket::abort
        } else {
            log::warning!("TCP socket dropped without being closed. Forcing closure.");
            tcp::Socket::close
        };
        block_on(self.with_mutable(end));
    }
}

#[cfg(test)]
mod tests;
