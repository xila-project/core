use alloc::vec::Vec;
use core::{
    future::poll_fn,
    task::{Context, Poll},
    time::Duration,
};
use embassy_futures::select::{Either, select};
use smoltcp::socket::dns::QueryHandle;

use super::stack::Stack;
use crate::{DnsQueryKind, IpAddress, ResolveResult};

/// Interval between two checks of the interface state during a query.
const STATE_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// A started name query. The slot of the query is freed with its result, or
/// when the query is dropped before.
pub(super) struct Query<'a> {
    stack: &'a Stack,
    /// `None` after the result, because the slot is then free.
    handle: Option<QueryHandle>,
}

impl<'a> Query<'a> {
    pub(super) async fn start(
        stack: &'a Stack,
        host: &str,
        kind: DnsQueryKind,
    ) -> ResolveResult<Self> {
        let handle = stack
            .with_mutable(|stack| stack.start_dns_query(host, kind))
            .await?;
        Ok(Self {
            stack,
            handle: Some(handle),
        })
    }

    /// Wait for the result. A disabled interface ends the query with
    /// `NetworkDown`. No event reports that state, so a timer checks it.
    pub(super) async fn result(mut self) -> ResolveResult<Vec<IpAddress>> {
        loop {
            let result = poll_fn(|context| self.poll(context));
            if let Either::First(result) = select(result, task::sleep(STATE_CHECK_INTERVAL)).await {
                return result;
            }
        }
    }

    fn poll(&mut self, context: &mut Context<'_>) -> Poll<ResolveResult<Vec<IpAddress>>> {
        let Some(handle) = self.handle else {
            return Poll::Pending;
        };
        let result = self.stack.poll_with_mutable(context, |stack, context| {
            stack.get_dns_query_result(handle, Some(context.waker()))
        });
        if result.is_ready() {
            self.handle = None;
        }
        result
    }
}

impl Drop for Query<'_> {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            // No task holds the stack lock across an await, so this wait is
            // short.
            embassy_futures::block_on(
                self.stack
                    .with_mutable(|stack| stack.cancel_dns_query(handle)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, format, string::String};
    use smoltcp::socket::dns;

    use super::*;
    use crate::manager::{runner::WakeSignal, stack::StackInner};
    use io_error::ResolveError;

    /// An interface without a runner: the name server never answers.
    fn silent_stack() -> Stack {
        let time_manager = Box::leak(Box::new(
            time::Manager::new(&testing_support::TimeDevice).unwrap(),
        ));
        let (mut device, controller) = crate::create_loopback_device();
        let inner = StackInner::new(
            "test",
            &mut device,
            controller,
            1,
            crate::get_smoltcp_time(time_manager),
            time_manager,
        );
        Stack::new(inner, WakeSignal::default())
    }

    async fn lookup(stack: &Stack) -> ResolveResult<Vec<IpAddress>> {
        Query::start(stack, "xila.example", DnsQueryKind::A)
            .await?
            .result()
            .await
    }

    /// The name query socket, as text. It shows each slot.
    async fn slots(stack: &Stack) -> String {
        stack
            .with_mutable(|stack| {
                let handle = stack.get_dns_socket_handle();
                format!("{:?}", stack.sockets.get::<dns::Socket>(handle))
            })
            .await
    }

    #[task::test]
    async fn a_cancelled_query_frees_its_slot() {
        let stack = silent_stack();
        for _ in 0..10 {
            let limit = task::sleep(Duration::from_millis(1));
            assert!(matches!(
                select(lookup(&stack), limit).await,
                Either::Second(())
            ));
        }
        let slots = slots(&stack).await;
        assert!(slots.contains("queries: Owned([None])"), "{slots}");
    }

    #[task::test]
    async fn a_query_asks_for_one_record_type() {
        let stack = silent_stack();
        for kind in [
            DnsQueryKind::empty(),
            DnsQueryKind::A | DnsQueryKind::Aaaa,
            DnsQueryKind::Cname | DnsQueryKind::Ns,
            DnsQueryKind::all(),
        ] {
            let query = Query::start(&stack, "xila.example", kind).await;
            assert_eq!(
                query.err(),
                Some(ResolveError::UnsupportedQuery),
                "{kind:?}"
            );
        }
        for kind in DnsQueryKind::all().iter() {
            let query = Query::start(&stack, "xila.example", kind).await;
            assert!(query.is_ok(), "{kind:?}");
        }
    }

    #[task::test]
    async fn a_query_ends_when_its_interface_is_disabled() {
        let stack = silent_stack();
        let disable = async {
            task::sleep(Duration::from_millis(1)).await;
            stack.with_mutable(|stack| stack.set_state(false)).await;
            task::sleep(STATE_CHECK_INTERVAL * 5).await;
        };
        assert!(matches!(
            select(lookup(&stack), disable).await,
            Either::First(Err(ResolveError::NetworkDown))
        ));
        let slots = slots(&stack).await;
        assert!(slots.contains("queries: Owned([None])"), "{slots}");
    }
}
