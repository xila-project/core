use core::task::{Context, Poll};

use crate::manager::stack::Stack;
use smoltcp::iface::SocketHandle;

pub(crate) struct SocketContext {
    pub handle: SocketHandle,
    pub stack: Stack,
    pub closed: bool,
    pub was_connected: bool,
    #[cfg(feature = "transport_layer_security")]
    pub tls_slot: Option<crate::tls::ConnectionSlot>,
}

impl SocketContext {
    pub(crate) async fn with<F, S, R>(&self, f: F) -> R
    where
        F: FnOnce(&S) -> R,
        S: smoltcp::socket::AnySocket<'static>,
    {
        self.stack
            .with(|stack_inner| {
                let socket = stack_inner.sockets.get::<S>(self.handle);
                f(socket)
            })
            .await
    }

    pub(crate) async fn with_mutable<F, S, R>(&self, f: F) -> R
    where
        F: FnOnce(&mut S) -> R,
        S: smoltcp::socket::AnySocket<'static>,
    {
        self.stack
            .with_mutable(|stack_inner| {
                let socket = stack_inner.sockets.get_mut::<S>(self.handle);
                f(socket)
            })
            .await
    }

    pub(crate) fn poll_with<F, S, R>(&self, context: &mut Context<'_>, f: F) -> Poll<R>
    where
        F: FnOnce(&S, &mut Context<'_>) -> Poll<R>,
        S: smoltcp::socket::AnySocket<'static>,
    {
        self.stack.poll_with(context, |stack_inner, context| {
            let socket = stack_inner.sockets.get::<S>(self.handle);

            f(socket, context)
        })
    }

    pub(crate) fn poll_with_mutable<F, S, R>(
        &self,
        context: &mut core::task::Context<'_>,
        f: F,
    ) -> Poll<R>
    where
        F: FnOnce(&mut S, &mut Context<'_>) -> Poll<R>,
        S: smoltcp::socket::AnySocket<'static>,
    {
        self.stack
            .poll_with_mutable(context, |stack_inner, context| {
                let socket = stack_inner.sockets.get_mut::<S>(self.handle);

                f(socket, context)
            })
    }
}

impl Drop for SocketContext {
    fn drop(&mut self) {
        // The context owns this handle. Closing a protocol socket alone leaves
        // its owned buffers in the SocketSet, even after the wrapper is gone.
        // Retire it for every protocol and explicit/implicit close path; TCP
        // storage remains owned by the runner until shutdown is dispatched.
        embassy_futures::block_on(self.stack.with_mutable(|stack| {
            stack.retire_socket(
                self.handle,
                #[cfg(feature = "transport_layer_security")]
                self.tls_slot.take(),
            );
        }));
    }
}
