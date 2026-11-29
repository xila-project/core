use crate::manager::stack::Stack;
use core::time::Duration;
use embassy_futures::select::select;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use portable_atomic_util::Arc;
use smoltcp::phy::Device;

/// A signal used to wake the runner when socket activity occurs.
pub(crate) type WakeSignal = Arc<Signal<CriticalSectionRawMutex, ()>>;

pub(crate) struct StackRunner<T> {
    stack: Stack,
    device: T,
    wake_signal: WakeSignal,
}

const MAX_POLL_INTERVAL: Duration = Duration::from_millis(20);

impl<T> StackRunner<T>
where
    T: Device,
{
    pub(crate) fn new(stack: Stack, device: T, wake_signal: WakeSignal) -> Self {
        Self {
            stack,
            device,
            wake_signal,
        }
    }

    pub(crate) async fn run(&mut self) -> ! {
        loop {
            let (next_poll_in, changed) = self
                .stack
                .with_mutable_no_wake(|stack_inner| {
                    if stack_inner.enabled {
                        stack_inner.poll(&mut self.device)
                    } else {
                        stack_inner.reap_retired_sockets();
                        (None, false)
                    }
                })
                .await;
            if changed {
                file_system::readiness::notify_readiness();
            }

            let sleep_duration = match next_poll_in {
                Some(d) if d.is_zero() => {
                    embassy_futures::yield_now().await;
                    continue;
                }
                Some(d) => d.min(MAX_POLL_INTERVAL),
                None => MAX_POLL_INTERVAL,
            };

            select(task::sleep(sleep_duration), self.wake_signal.wait()).await;
        }
    }
}
