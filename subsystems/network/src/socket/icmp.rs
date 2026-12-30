use crate::{IcmpEndpoint, SocketContext};
use alloc::vec;
use core::{
    future::poll_fn,
    net::IpAddr,
    task::{Context, Poll},
    time::Duration,
};
use io_error::{Kind, Result};
use smoltcp::{
    socket::icmp,
    wire::{self, IpAddress},
};

pub struct IcmpSocket {
    context: SocketContext,
}

impl IcmpSocket {
    pub(crate) fn new(context: SocketContext) -> Self {
        Self { context }
    }

    pub async fn with<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&icmp::Socket<'static>) -> R,
    {
        self.context.with(f).await
    }

    pub async fn with_mutable<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&mut icmp::Socket<'static>) -> R,
    {
        self.context.with_mutable(f).await
    }

    pub fn poll_with<F, R>(&self, context: &mut Context<'_>, f: F) -> Poll<R>
    where
        F: FnOnce(&icmp::Socket, &mut Context<'_>) -> Poll<R>,
    {
        self.context.poll_with(context, f)
    }

    pub fn poll_with_mutable<F, R>(&self, context: &mut Context<'_>, f: F) -> Poll<R>
    where
        F: FnOnce(&mut icmp::Socket, &mut Context<'_>) -> Poll<R>,
    {
        self.context.poll_with_mutable(context, f)
    }

    fn poll_send_to(
        &self,
        context: &mut Context<'_>,
        buffer: &[u8],
        remote_endpoint: IpAddress,
    ) -> Poll<Result<()>> {
        self.poll_with_mutable(context, |socket, context| {
            let send_capacity_too_small = socket.payload_send_capacity() < buffer.len();
            if send_capacity_too_small {
                return Poll::Ready(Err(Kind::MessageTooLarge));
            }

            match socket.send_slice(buffer, remote_endpoint) {
                Ok(()) => Poll::Ready(Ok(())),
                Err(icmp::SendError::BufferFull) => {
                    socket.register_send_waker(context.waker());
                    Poll::Pending
                }
                Err(error @ icmp::SendError::Unaddressable) => {
                    Poll::Ready(Err(crate::error::icmp_send_error(
                        error,
                        socket.is_open(),
                        !remote_endpoint.is_unspecified(),
                    )))
                }
            }
        })
    }

    fn poll_receive_from(
        &self,
        context: &mut Context<'_>,
        buffer: &mut [u8],
    ) -> Poll<Result<(usize, IpAddr)>> {
        self.poll_with_mutable(context, |socket, context| match socket.recv_slice(buffer) {
            Ok((size, remote_endpoint)) => Poll::Ready(Ok((size, remote_endpoint.into()))),
            Err(icmp::RecvError::Truncated) => Poll::Ready(Err(Kind::DatagramTruncated)),
            Err(icmp::RecvError::Exhausted) => {
                socket.register_recv_waker(context.waker());

                self.context.stack.wake_runner();
                Poll::Pending
            }
        })
    }

    pub async fn bind(&self, endpoint: IcmpEndpoint) -> Result<()> {
        self.with_mutable(|socket: &mut icmp::Socket| socket.bind(endpoint))
            .await
            .map_err(crate::error::icmp_bind_error)?;
        Ok(())
    }

    pub async fn can_write(&self) -> bool {
        self.with(icmp::Socket::can_send).await
    }

    pub async fn can_read(&self) -> bool {
        self.with(icmp::Socket::can_recv).await
    }

    pub async fn write_to(&self, buffer: &[u8], endpoint: impl Into<IpAddr>) -> Result<()> {
        let address = endpoint.into().into();

        poll_fn(|context| self.poll_send_to(context, buffer, address)).await
    }

    pub async fn read_from(&self, buffer: &mut [u8]) -> Result<(usize, IpAddr)> {
        poll_fn(|context| self.poll_receive_from(context, buffer)).await
    }

    pub async fn read_from_with_timeout(
        &self,
        buffer: &mut [u8],
        timeout: Duration,
    ) -> Result<(usize, IpAddr)> {
        use embassy_futures::select::{Either, select};

        let receive = poll_fn(|context| self.poll_receive_from(context, buffer));
        let sleep = task::sleep(timeout);

        match select(receive, sleep).await {
            Either::First(result) => result,
            Either::Second(_) => Err(Kind::TimedOut),
        }
    }

    /// Sends an ICMP echo request (ping) to the specified remote address and waits for a reply.
    /// Returns the round-trip time if successful.
    ///
    /// # Errors
    ///
    /// Returns an error if the ping request fails or times out.
    pub async fn ping(
        &self,
        remote_address: IpAddr,
        sequence_number: u16,
        identifier: u16,
        timeout: Duration,
        payload_size: usize,
    ) -> Result<Duration> {
        use wire::{Icmpv4Packet, Icmpv4Repr, Icmpv6Packet, Icmpv6Repr};

        // smoltcp stops the program for the unspecified address, and the
        // payload starts with a time of 8 bytes.
        if remote_address.is_unspecified() || payload_size < 8 {
            return Err(Kind::InvalidArgument);
        }

        // The packet also has a header, for IPv4 and for IPv6.
        const HEADER_SIZE: usize = 8;
        let capacity = self.get_payload_write_capacity().await;
        if payload_size > capacity.saturating_sub(HEADER_SIZE) {
            return Err(Kind::WouldBlock);
        }

        let mut echo_payload = vec![0u8; payload_size];
        let start_time = self.context.stack.time_manager().monotonic_now();

        let timestamp_millis = start_time.as_millis() as u64;
        echo_payload[0..8].copy_from_slice(&timestamp_millis.to_be_bytes());

        let mut stack_lock = self.context.stack.lock().await;

        let src_addr_v6 = if let IpAddr::V6(v6_addr) = remote_address {
            Some(stack_lock.interface.get_source_address_ipv6(&v6_addr))
        } else {
            None
        };

        let socket = stack_lock
            .sockets
            .get_mut::<icmp::Socket>(self.context.handle);

        let remote_endpoint = IpAddress::from(remote_address);

        let checksum_caps = smoltcp::phy::ChecksumCapabilities::default();

        match remote_address {
            IpAddr::V4(_) => {
                let icmp_repr = Icmpv4Repr::EchoRequest {
                    ident: identifier,
                    seq_no: sequence_number,
                    data: &echo_payload,
                };

                let icmp_payload = socket
                    .send(icmp_repr.buffer_len(), remote_endpoint)
                    .map_err(|e| {
                        crate::error::icmp_send_error(e, true, !remote_endpoint.is_unspecified())
                    })?;

                let mut icmp_packet = Icmpv4Packet::new_unchecked(icmp_payload);
                icmp_repr.emit(&mut icmp_packet, &checksum_caps);
            }
            IpAddr::V6(v6_addr) => {
                let icmp_repr = Icmpv6Repr::EchoRequest {
                    ident: identifier,
                    seq_no: sequence_number,
                    data: &echo_payload,
                };

                let icmp_payload = socket
                    .send(icmp_repr.buffer_len(), remote_endpoint)
                    .map_err(|e| {
                        crate::error::icmp_send_error(e, true, !remote_endpoint.is_unspecified())
                    })?;

                let src_addr = src_addr_v6.unwrap();
                let mut icmp_packet = Icmpv6Packet::new_unchecked(icmp_payload);
                icmp_repr.emit(&src_addr, &v6_addr, &mut icmp_packet, &checksum_caps);
            }
        }

        drop(stack_lock);

        self.context.stack.wake_runner();

        loop {
            let now = self.context.stack.time_manager().monotonic_now();
            let remaining = remaining_timeout(start_time, now, timeout)?;

            let mut recv_buffer = [0u8; 256];
            let result = self
                .read_from_with_timeout(&mut recv_buffer, remaining)
                .await;

            match result {
                Ok((size, addr)) if addr == remote_address => {
                    // Parse the received packet
                    let is_valid_reply = match remote_address {
                        IpAddr::V4(_) => {
                            if let Ok(packet) = Icmpv4Packet::new_checked(&recv_buffer[..size]) {
                                if let Ok(repr) = Icmpv4Repr::parse(&packet, &checksum_caps) {
                                    matches!(
                                        repr,
                                        Icmpv4Repr::EchoReply {
                                            ident: id,
                                            seq_no,
                                            ..
                                        } if id == identifier && seq_no == sequence_number
                                    )
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        }
                        IpAddr::V6(v6_addr) => {
                            if let Ok(packet) = Icmpv6Packet::new_checked(&recv_buffer[..size]) {
                                let src_addr = self
                                    .context
                                    .stack
                                    .with_mutable(|s| s.interface.get_source_address_ipv6(&v6_addr))
                                    .await;

                                if let Ok(repr) =
                                    Icmpv6Repr::parse(&v6_addr, &src_addr, &packet, &checksum_caps)
                                {
                                    matches!(
                                        repr,
                                        Icmpv6Repr::EchoReply {
                                            ident: id,
                                            seq_no,
                                            ..
                                        } if id == identifier && seq_no == sequence_number
                                    )
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        }
                    };

                    if is_valid_reply {
                        let end_time = self.context.stack.time_manager().monotonic_now();
                        let rtt = end_time - start_time;
                        return Ok(rtt);
                    }
                }
                Ok(_) => {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub async fn flush(&self) -> () {
        poll_fn(|context| {
            self.poll_with_mutable(context, |socket, context| {
                if socket.send_queue() == 0 {
                    Poll::Ready(())
                } else {
                    socket.register_send_waker(context.waker());
                    Poll::Pending
                }
            })
        })
        .await
    }

    pub async fn is_open(&self) -> bool {
        self.with(icmp::Socket::is_open).await
    }

    pub async fn get_packet_read_capacity(&self) -> usize {
        self.with(icmp::Socket::packet_recv_capacity).await
    }

    pub async fn get_packet_write_capacity(&self) -> usize {
        self.with(icmp::Socket::packet_send_capacity).await
    }

    pub async fn get_payload_read_capacity(&self) -> usize {
        self.with(icmp::Socket::payload_recv_capacity).await
    }

    pub async fn get_payload_write_capacity(&self) -> usize {
        self.with(icmp::Socket::payload_send_capacity).await
    }

    pub async fn get_hop_limit(&self) -> Option<u8> {
        self.with(icmp::Socket::hop_limit).await
    }

    pub async fn set_hop_limit(&self, hop_limit: Option<u8>) -> () {
        self.with_mutable(|socket: &mut icmp::Socket| {
            socket.set_hop_limit(hop_limit);
        })
        .await
    }
}

fn remaining_timeout(start: Duration, now: Duration, timeout: Duration) -> Result<Duration> {
    let remaining = timeout.saturating_sub(now.saturating_sub(start));
    if remaining.is_zero() {
        Err(Kind::TimedOut)
    } else {
        Ok(remaining)
    }
}

#[cfg(test)]
mod timeout_tests {
    use super::*;

    #[test]
    fn unrelated_packets_do_not_restart_ping_timeout_budget() {
        let start = Duration::from_secs(10);
        let timeout = Duration::from_secs(30);
        assert_eq!(
            remaining_timeout(start, Duration::from_secs(39), timeout).unwrap(),
            Duration::from_secs(1)
        );
        assert_eq!(
            remaining_timeout(start, Duration::from_secs(40), timeout),
            Err(Kind::TimedOut)
        );
        assert_eq!(
            remaining_timeout(start, Duration::from_secs(41), timeout),
            Err(Kind::TimedOut)
        );
    }
}

#[cfg(test)]
mod argument_tests {
    use super::*;
    use crate::tests::initialize;

    #[task::test]
    async fn ping_refuses_arguments_that_stop_the_program() {
        let socket = initialize()
            .await
            .new_icmp_socket(256, 256, 1, 1, Some("loopback0"))
            .await
            .unwrap();
        for (address, payload_size) in [
            (IpAddr::from([0; 4]), 32),
            (IpAddr::from([0u16; 8]), 32),
            (IpAddr::from([127, 0, 0, 1]), 7),
        ] {
            assert_eq!(
                socket
                    .ping(address, 0, 1, Duration::from_secs(1), payload_size)
                    .await,
                Err(Kind::InvalidArgument)
            );
        }
    }

    #[task::test]
    async fn an_interface_answers_requests_of_both_address_families() {
        use smoltcp::{phy, wire::Icmpv4Message};

        let addresses = [
            IpAddr::from([127, 0, 0, 1]),
            core::net::Ipv6Addr::LOCALHOST.into(),
        ];
        let prefixes = addresses.map(|address| crate::IpCidr::new(address.into(), 8));
        let device = phy::Loopback::new(phy::Medium::Ethernet);
        let manager = crate::tests::second_manager("icmp0", device, &prefixes).await;
        let socket = manager.new_icmp_socket(1024, 1024, 4, 4, None).await;
        let socket = socket.unwrap();
        socket.bind(IcmpEndpoint::Ident(7)).await.unwrap();
        for address in addresses {
            let limit = Duration::from_secs(5);
            let time = socket.ping(address, 1, 7, limit, 56).await.unwrap();
            assert!(time < limit);
        }

        // The same with a packet of the caller.
        let request = wire::Icmpv4Repr::EchoRequest {
            ident: 7,
            seq_no: 2,
            data: b"datagram",
        };
        let mut packet = [0; 16];
        request.emit(
            &mut wire::Icmpv4Packet::new_unchecked(&mut packet[..]),
            &phy::ChecksumCapabilities::default(),
        );
        socket.write_to(&packet, addresses[0]).await.unwrap();
        loop {
            let mut buffer = [0; 64];
            let (size, source) = socket.read_from(&mut buffer).await.unwrap();
            assert_eq!(source, addresses[0]);
            let answer = wire::Icmpv4Packet::new_checked(&buffer[..size]).unwrap();
            assert_eq!(answer.data(), b"datagram");
            // The socket also gets the request.
            if answer.msg_type() == Icmpv4Message::EchoReply {
                break;
            }
        }
        assert_eq!(
            socket.write_to(&packet, [0; 4]).await,
            Err(Kind::DestinationRequired)
        );
    }

    #[task::test]
    async fn ping_checks_the_payload_size_before_the_allocation() {
        let socket = initialize()
            .await
            .new_icmp_socket(256, 256, 1, 1, Some("loopback0"))
            .await
            .unwrap();
        for (payload_size, error) in [
            (248, Kind::TimedOut),
            (249, Kind::WouldBlock),
            (usize::MAX, Kind::WouldBlock),
        ] {
            let timeout = Duration::from_millis(1);
            let address = IpAddr::from([127, 0, 0, 1]);
            assert_eq!(
                socket.ping(address, 0, 1, timeout, payload_size).await,
                Err(error)
            );
        }
    }
}
