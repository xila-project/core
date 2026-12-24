//! TCP client device ABI for `/devices/network/tcp_client`.
//!
//! Each opening of the device is at most one TCP connection to one server.
//!
//! # Use
//!
//! 1. Open the node for reading and writing.
//! 2. Send [`CONNECT`] with [`ConnectParameters`]. The first call starts the name
//!    resolution and the connection. While they run, `CONNECT`, `read` and `write`
//!    are pending: a WebAssembly application, and a file in non-blocking mode, get
//!    `WouldBlock` and repeat the call later. A `read` or a `write` of such a file
//!    can also return `WouldBlock` while the network stack is busy.
//! 3. `CONNECT` succeeds after the connection opens. `read` and `write` then carry the
//!    bytes of the stream. Each of them can transfer fewer bytes than asked for.
//! 4. `read` returns zero after the server closes its side.
//! 5. Close the node to close the connection.
//!
//! A later `CONNECT` on the same opening reports the state of the connection and
//! ignores its parameters. A connection that failed stays failed: `CONNECT`, `read`
//! and `write` return its error. Open the node again for a new connection. Before the
//! first `CONNECT`, `read` and `write` return `NotConnected`.
//!
//! # Errors
//!
//! | Error | Cause |
//! |---|---|
//! | `InvalidArgument` | the parameters are not valid |
//! | `Unsupported` | the parameters ask for TLS |
//! | `TimedOut` | the connection did not open within the time limit |
//! | `ConnectionReset` | the server refused or reset the connection |
//!
//! A name that does not resolve gives the error of the resolver (`ResolverFailure`),
//! and a board without a network gives `NetworkDown`.
//!
//! # WebAssembly
//!
//! An application sends [`CONNECT`] with `fd_control`: command `0x81007400`, an input
//! of 256 bytes at an address that is a multiple of 16, and an output of zero bytes.

use file_system::define_command;
use shared::plain_data;

/// Version of [`ConnectParameters`].
pub const ABI_VERSION: u16 = 1;

/// The longest host name or address, in bytes.
pub const MAXIMUM_HOST_LENGTH: usize = 240;

/// Reserved flag for Transport Layer Security. The device does not implement it.
pub const CONNECT_TLS: u16 = 1 << 0;

plain_data! {
    /// The parameters of [`CONNECT`]. The structure has 256 bytes and no padding.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct ConnectParameters {
        /// [`ABI_VERSION`].
        pub version: u16,
        /// Zero, or [`CONNECT_TLS`].
        pub flags: u16,
        /// The port of the server, not zero.
        pub port: u16,
        /// The number of bytes of `host` that hold the host.
        pub host_length: u16,
        /// The time limit for the name resolution and the connection together, in
        /// milliseconds, not zero.
        pub timeout_milliseconds: u32,
        /// Zero.
        pub reserved: u32,
        /// The name or the IPv4 or IPv6 address of the server, in UTF-8.
        pub host: [u8; MAXIMUM_HOST_LENGTH],
    }
}

impl ConnectParameters {
    /// Parameters for a plain connection. `None` when `host` is too long.
    pub fn new(host: &str, port: u16, timeout_milliseconds: u32) -> Option<Self> {
        let mut bytes = [0; MAXIMUM_HOST_LENGTH];
        bytes
            .get_mut(..host.len())?
            .copy_from_slice(host.as_bytes());
        Some(Self {
            version: ABI_VERSION,
            flags: 0,
            port,
            host_length: host.len() as u16,
            timeout_milliseconds,
            reserved: 0,
            host: bytes,
        })
    }
}

const _: () = assert!(core::mem::size_of::<ConnectParameters>() == 256);

define_command!(
    CONNECT,
    Write,
    crate::kind::TCP_CLIENT,
    0,
    ConnectParameters,
    ()
);
